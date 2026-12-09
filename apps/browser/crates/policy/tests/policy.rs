use policy::youtube_url::{ChannelRef, YtRoute, route};
use policy::{ChannelInfo, FrameKind, Policy, Usage, Verdict};
use url::Url;

const MAIN: FrameKind = FrameKind::Main;

fn base() -> Policy {
    Policy::from_json(
        r#"{
            "allowed_domains": ["wikipedia.org", "*.KhanAcademy.org"],
            "blocked_domains": ["bad.wikipedia.org"],
            "youtube": { "allowed_channels": ["UCxxxxxxxxxxxxxxxxxxxxxx", "@GoodChannel"] },
            "daily_limit_minutes": 60
        }"#,
    )
    .expect("valid policy")
}

fn denied(v: Verdict) -> bool {
    matches!(v, Verdict::Deny(_))
}

const WATCH: &str = "https://www.youtube.com/watch?v=dQw4w9WgXcQ";
const SHORT: &str = "https://www.youtube.com/shorts/dQw4w9WgXcQ";

/// The verdict for a video once its channel is known.
fn video_verdict(p: &Policy, info: &ChannelInfo) -> Verdict {
    p.evaluate_known(WATCH, MAIN, info)
}

// ---- validation ---------------------------------------------------------------

#[test]
fn shipped_example_policy_is_valid() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../config/policy.json");
    Policy::load(std::path::Path::new(path)).expect("config/policy.json must validate");
}

#[test]
fn rejects_unknown_fields_and_bad_values() {
    assert!(Policy::from_json(r#"{"alowed_domains": []}"#).is_err(), "typo must not be ignored");
    assert!(Policy::from_json(r#"{"extensions": true}"#).is_err());
    assert!(Policy::from_json(r#"{"daily_limit_minutes": 5000}"#).is_err());
    assert!(Policy::from_json(r#"{"allowed_domains": ["https://x.org/path"]}"#).is_err());
    assert!(Policy::from_json(r#"{"allowed_domains": ["nodot"]}"#).is_err());
    assert!(Policy::from_json(r#"{"youtube": {"allowed_channels": ["UCshort"]}}"#).is_err());
    assert!(Policy::from_json(r#"{"youtube": {"api_key": "bad key!"}}"#).is_err());
    assert!(Policy::from_json("not json").is_err());
}

#[test]
fn normalizes_domains_and_handles() {
    let p = base();
    assert_eq!(p.allowed_domains, vec!["wikipedia.org", "khanacademy.org"]);
    assert!(p.youtube.allowed_channels.contains(&"@goodchannel".to_string()));
}

#[test]
fn lockdown_denies_everything_external() {
    let p = Policy::lockdown();
    assert!(denied(p.evaluate("https://wikipedia.org/", MAIN)));
    assert!(denied(p.evaluate("https://www.youtube.com/watch?v=dQw4w9WgXcQ", MAIN)));
    assert_eq!(p.evaluate("safe://start/", MAIN), Verdict::Allow);
}

// ---- domains & schemes --------------------------------------------------------

#[test]
fn domain_allowlist_with_subdomains() {
    let p = base();
    assert_eq!(p.evaluate("https://en.wikipedia.org/wiki/Rust", MAIN), Verdict::Allow);
    assert_eq!(p.evaluate("https://wikipedia.org/", MAIN), Verdict::Allow);
    assert_eq!(p.evaluate("https://WWW.KhanAcademy.org./math", MAIN), Verdict::Allow);
    assert!(denied(p.evaluate("https://bad.wikipedia.org/", MAIN)), "blocklist wins");
    assert!(denied(p.evaluate("https://evilwikipedia.org/", MAIN)), "suffix must be a label");
    assert!(denied(p.evaluate("https://wikipedia.org.evil.com/", MAIN)));
    assert!(denied(p.evaluate("https://example.com/", MAIN)));
}

#[test]
fn userinfo_trick_does_not_fool_host_check() {
    let p = base();
    assert!(denied(p.evaluate("https://wikipedia.org@evil.com/", MAIN)));
}

#[test]
fn allow_mode_uses_blocklist() {
    let p = Policy::from_json(r#"{"default_policy":"allow","blocked_domains":["bad.com"]}"#).unwrap();
    assert_eq!(p.evaluate("https://anything.org/", MAIN), Verdict::Allow);
    assert!(denied(p.evaluate("https://www.bad.com/", MAIN)));
}

#[test]
fn schemes() {
    let p = base();
    for url in [
        "file:///etc/passwd",
        "chrome://settings",
        "devtools://devtools/x",
        "view-source:https://wikipedia.org",
        "javascript:alert(1)",
        "data:text/html,hi",
        "ftp://wikipedia.org/",
        "safe://evil/",
    ] {
        assert!(denied(p.evaluate(url, MAIN)), "{url} must be denied");
    }
    assert_eq!(p.evaluate("about:blank", MAIN), Verdict::Allow);
    assert_eq!(p.evaluate("data:text/html,hi", FrameKind::Sub), Verdict::Allow);
    assert_eq!(p.evaluate("safe://blocked/?url=x", MAIN), Verdict::Allow);
}

// ---- YouTube ------------------------------------------------------------------

#[test]
fn youtube_routes() {
    let r = |u: &str| route(&Url::parse(u).unwrap());
    assert_eq!(r("https://www.youtube.com/"), YtRoute::Home);
    assert_eq!(r("https://www.youtube.com/watch?v=dQw4w9WgXcQ&list=PL1"), YtRoute::Watch("dQw4w9WgXcQ".into()));
    assert_eq!(r("https://youtu.be/dQw4w9WgXcQ?t=3"), YtRoute::Watch("dQw4w9WgXcQ".into()));
    assert_eq!(r("https://m.youtube.com/shorts/dQw4w9WgXcQ"), YtRoute::Short("dQw4w9WgXcQ".into()));
    assert_eq!(r("https://www.youtube-nocookie.com/embed/dQw4w9WgXcQ"), YtRoute::Embed("dQw4w9WgXcQ".into()));
    assert_eq!(r("https://www.youtube.com/@Foo/videos"), YtRoute::Channel(ChannelRef::Handle("@foo".into())));
    assert_eq!(r("https://www.youtube.com/results?search_query=x"), YtRoute::Search);
    assert_eq!(r("https://www.youtube.com/watch?v=bad"), YtRoute::Other);
    assert_eq!(r("https://www.youtube.com/watch"), YtRoute::Other);
}

#[test]
fn youtube_restricted_mode() {
    let p = base();
    let v = |u: &str| p.evaluate(u, MAIN);
    assert_eq!(v("https://www.youtube.com/watch?v=dQw4w9WgXcQ"), Verdict::CheckVideo("dQw4w9WgXcQ".into()));
    assert_eq!(v("https://youtu.be/dQw4w9WgXcQ"), Verdict::CheckVideo("dQw4w9WgXcQ".into()));
    assert_eq!(p.evaluate("https://www.youtube.com/embed/dQw4w9WgXcQ", FrameKind::Sub), Verdict::CheckVideo("dQw4w9WgXcQ".into()));
    assert_eq!(v("https://www.youtube.com/@goodchannel"), Verdict::Allow);
    assert_eq!(v("https://www.youtube.com/channel/UCxxxxxxxxxxxxxxxxxxxxxx/videos"), Verdict::Allow);
    // The list also has a channel ID, which this handle might belong to: look it up.
    assert_eq!(v("https://www.youtube.com/@otherchannel"), Verdict::CheckChannel("@otherchannel".into()));
    assert!(denied(v("https://www.youtube.com/")));
    assert!(denied(v("https://www.youtube.com/shorts/dQw4w9WgXcQ")));
    assert!(denied(v("https://www.youtube.com/results?search_query=x")));
    assert!(denied(v("https://www.youtube.com/playlist?list=PL1")));
    assert!(denied(v("https://www.youtube.com/feed/trending")));
    assert!(denied(v("https://www.youtube.com/c/legacy")));
}

#[test]
fn youtube_redirect_evaluates_target_once() {
    let p = base();
    let ok = "https://www.youtube.com/redirect?q=https%3A%2F%2Fen.wikipedia.org%2F";
    assert_eq!(p.evaluate(ok, MAIN), Verdict::Allow);
    let bad = "https://www.youtube.com/redirect?q=https%3A%2F%2Fevil.com%2F";
    assert!(denied(p.evaluate(bad, MAIN)));
    let nested = "https://www.youtube.com/redirect?q=https%3A%2F%2Fwww.youtube.com%2Fredirect%3Fq%3Dhttps%3A%2F%2Fevil.com";
    assert!(denied(p.evaluate(nested, MAIN)));
}

#[test]
fn youtube_flags_allow_search_and_shorts() {
    let p = Policy::from_json(
        r#"{"youtube":{"allowed_channels":["@good"],"allow_search":true,"allow_shorts":true}}"#,
    )
    .unwrap();
    assert_eq!(p.evaluate("https://www.youtube.com/results?search_query=x", MAIN), Verdict::Allow);
    assert_eq!(
        p.evaluate("https://www.youtube.com/shorts/dQw4w9WgXcQ", MAIN),
        Verdict::CheckVideo("dQw4w9WgXcQ".into())
    );
    // With channel lists, only the approved channels' Shorts.
    let channel = |h: &str| ChannelInfo { handle: Some(h.into()), ..Default::default() };
    assert_eq!(p.evaluate_known(SHORT, MAIN, &channel("@good")), Verdict::Allow);
    assert!(denied(p.evaluate_known(SHORT, MAIN, &channel("@other"))));
}

#[test]
fn youtube_unrestricted_follows_domain_rules() {
    let off = Policy::from_json(r#"{"allowed_domains":["wikipedia.org"]}"#).unwrap();
    assert!(denied(off.evaluate("https://www.youtube.com/watch?v=dQw4w9WgXcQ", MAIN)));
    let open = Policy::from_json(r#"{"allowed_domains":["youtube.com"]}"#).unwrap();
    assert_eq!(open.evaluate("https://www.youtube.com/watch?v=dQw4w9WgXcQ", MAIN), Verdict::Allow);
    assert!(denied(open.evaluate("https://www.youtube.com/shorts/dQw4w9WgXcQ", MAIN)), "shorts flag still applies");
}

#[test]
fn video_verdict_matches_id_or_handle() {
    let p = base();
    let by_id = ChannelInfo { id: Some("UCxxxxxxxxxxxxxxxxxxxxxx".into()), ..Default::default() };
    let by_handle = ChannelInfo { handle: Some("@GoodChannel".into()), ..Default::default() };
    let other = ChannelInfo { id: Some("UCyyyyyyyyyyyyyyyyyyyyyy".into()), handle: Some("@x".into()), title: Some("X".into()) };
    assert_eq!(video_verdict(&p, &by_id), Verdict::Allow);
    assert_eq!(video_verdict(&p, &by_handle), Verdict::Allow);
    assert!(denied(video_verdict(&p, &other)));
    assert!(denied(video_verdict(&p, &ChannelInfo::default())));
}

#[test]
fn managed_channels_unlock_signin_studio_and_comments() {
    let p = Policy::from_json(
        r#"{"youtube":{"allowed_channels":["@good"],"managed_channels":["@Mine"]}}"#,
    )
    .unwrap();
    let v = |u: &str| p.evaluate(u, MAIN);
    assert_eq!(p.youtube.managed_channels, vec!["@mine"]);
    assert_eq!(v("https://www.youtube.com/@mine/videos"), Verdict::Allow);
    assert_eq!(v("https://studio.youtube.com/channel/UCxxxxxxxxxxxxxxxxxxxxxx/videos"), Verdict::Allow);
    assert_eq!(v("https://accounts.google.com/ServiceLogin?service=youtube"), Verdict::Allow);
    assert_eq!(v("https://accounts.youtube.com/accounts/SetSID"), Verdict::Allow);
    assert_eq!(v("https://accounts.google.co.il/accounts/SetSID?ssdc=1"), Verdict::Allow, "end of sign-in in Israel");
    assert_eq!(v("https://www.youtube.com/signin?action_handle_signin=true"), Verdict::Allow);
    assert_eq!(v("https://www.youtube.com/account"), Verdict::Allow);
    assert!(denied(v("https://mail.google.com/")), "only sign-in, not the rest of Google");
    assert!(denied(v("https://myaccount.google.com/")));
    assert!(denied(v("https://www.youtube.com/@other")));

    let mine = ChannelInfo { handle: Some("@mine".into()), ..Default::default() };
    let good = ChannelInfo { handle: Some("@good".into()), ..Default::default() };
    assert_eq!(video_verdict(&p, &mine), Verdict::Allow, "own videos are watchable");
    assert!(p.channel_managed(&mine));
    assert!(!p.channel_managed(&good), "approved is not the same as owned");

    // Shorts are off, except the child's own.
    assert_eq!(v(SHORT), Verdict::CheckVideo("dQw4w9WgXcQ".into()));
    assert_eq!(p.evaluate_known(SHORT, MAIN, &mine), Verdict::Allow, "own Shorts are watchable");
    assert!(denied(p.evaluate_known(SHORT, MAIN, &good)), "an approved channel's Shorts stay off");
    let theirs = p.evaluate_known(SHORT, MAIN, &ChannelInfo { title: Some("Other".into()), ..Default::default() });
    assert_eq!(theirs, Verdict::Deny("Shorts from Other are turned off. Only your own Shorts can be watched.".into()));
    assert_eq!(p.evaluate_known(WATCH, MAIN, &good), Verdict::Allow, "the Shorts check is only for Shorts");

    // Without managed channels none of this is reachable.
    let b = base();
    assert!(denied(b.evaluate("https://studio.youtube.com/", MAIN)));
    assert!(denied(b.evaluate("https://accounts.google.com/ServiceLogin", MAIN)));
    assert!(denied(b.evaluate("https://accounts.google.co.il/accounts/SetSID", MAIN)));
    assert!(denied(b.evaluate("https://www.youtube.com/signin", MAIN)));
    assert!(Policy::from_json(r#"{"youtube":{"managed_channels":["bad handle"]}}"#).is_err());
}

// ---- usage --------------------------------------------------------------------

#[test]
fn usage_accounting_and_day_rollover() {
    let mut u = Usage::default();
    u.add("2026-12-01", 30 * 60, Some("wikipedia.org"));
    u.add("2026-12-01", 30 * 60, Some("wikipedia.org"));
    assert_eq!(u.per_host["wikipedia.org"], 3600);
    assert!(u.exhausted("2026-12-01", Some(60)));
    assert_eq!(u.remaining("2026-12-02", Some(60)), Some(3600), "new day resets");
    assert_eq!(u.remaining("2026-12-01", None), None);
    u.add("2026-12-02", 10, None);
    assert_eq!((u.date.as_str(), u.seconds), ("2026-12-02", 10));
    assert!(u.per_host.is_empty());
}

#[test]
fn extra_minutes_apply_to_their_date_only() {
    let p = Policy::from_json(
        r#"{"daily_limit_minutes": 60, "extra_minutes": {"2026-12-01": 30, "2026-12-02": -90}}"#,
    )
    .expect("valid");
    assert_eq!(p.limit_on("2026-12-01"), Some(90));
    assert_eq!(p.limit_on("2026-12-02"), Some(0), "never below zero");
    assert_eq!(p.limit_on("2026-12-03"), Some(60));
    let unlimited = Policy::from_json(r#"{"extra_minutes": {"2026-12-01": 30}}"#).expect("valid");
    assert_eq!(unlimited.limit_on("2026-12-01"), None);
    assert!(Policy::from_json(r#"{"extra_minutes": {"today": 30}}"#).is_err());
    assert!(Policy::from_json(r#"{"extra_minutes": {"2026-12-01": 5000}}"#).is_err());
}

#[test]
fn channel_ids_resolve_handle_pages_and_labels_grant_nothing() {
    let id = "UCAuUUnT6oDeKwE6v1NGQxug";
    let p = Policy::from_json(&format!(
        r#"{{"youtube": {{"allowed_channels": ["{id}"], "channel_labels": {{"{id}": "@ted"}}}}}}"#
    ))
    .expect("valid");
    // A handle page can't be judged from the handle alone: resolve it to an ID.
    assert_eq!(p.evaluate("https://www.youtube.com/@TED/videos", MAIN), Verdict::CheckChannel("@ted".into()));
    let resolved = |cid: &str| ChannelInfo { id: Some(cid.into()), handle: Some("@ted".into()), title: None };
    let page = "https://www.youtube.com/@TED/videos";
    assert_eq!(p.evaluate_known(page, MAIN, &resolved(id)), Verdict::Allow);
    assert!(denied(p.evaluate_known(page, MAIN, &resolved("UCxxxxxxxxxxxxxxxxxxxxxx"))), "same handle, other channel");
    // The label is display only.
    assert!(denied(video_verdict(&p, &ChannelInfo { handle: Some("@ted".into()), ..Default::default() })));
    assert_eq!(p.youtube.label(id), "@ted");
    assert_eq!(p.evaluate(&format!("https://www.youtube.com/channel/{id}"), MAIN), Verdict::Allow);
    // Handle-only lists keep working without lookups.
    let handles = Policy::from_json(r#"{"youtube": {"allowed_channels": ["@ted"]}}"#).expect("valid");
    assert!(denied(handles.evaluate("https://www.youtube.com/@other", MAIN)));
    assert_eq!(handles.evaluate("https://www.youtube.com/@TED", MAIN), Verdict::Allow);
    // Labels must be keyed by real channel IDs.
    assert!(Policy::from_json(r#"{"youtube": {"channel_labels": {"@ted": "x"}}}"#).is_err());
}

// ---- categories (sites open during set hours) -----------------------------------

fn hours_policy() -> Policy {
    Policy::from_json(
        r#"{
            "allowed_domains": ["gmail.com"],
            "categories": {
                "educational": { "hours": "07:00-22:00", "sites": ["khanacademy.org"] },
                "entertainment": { "hours": "14:00-22:00", "sites": ["www.Fun.com", "bad.example.org"] },
                "night": { "hours": "20:00-02:00", "sites": ["owl.org"] }
            },
            "blocked_domains": ["bad.example.org"]
        }"#,
    )
    .expect("valid policy")
}

const fn at(h: u16, m: u16) -> u16 {
    h * 60 + m
}

#[test]
fn categories_open_only_during_their_hours() {
    let p = hours_policy();
    let v = |url: &str, now: u16| p.evaluate_at(url, MAIN, now);
    assert_eq!(v("https://khanacademy.org/math", at(7, 0)), Verdict::Allow, "start is included");
    assert!(denied(v("https://khanacademy.org/", at(6, 59))));
    assert!(denied(v("https://khanacademy.org/", at(22, 0))), "end is not included");
    assert_eq!(v("https://www.fun.com/", at(14, 30)), Verdict::Allow);
    assert!(denied(v("https://www.fun.com/", at(13, 59))));
    assert_eq!(v("https://gmail.com/", at(3, 0)), Verdict::Allow, "allowed_domains are always open");
    assert!(denied(v("https://bad.example.org/", at(15, 0))), "blocked wins over a category");
    // Past midnight.
    assert_eq!(v("https://owl.org/", at(23, 0)), Verdict::Allow);
    assert_eq!(v("https://owl.org/", at(1, 59)), Verdict::Allow);
    assert!(denied(v("https://owl.org/", at(2, 0))));
    assert!(denied(v("https://owl.org/", at(12, 0))));
}

#[test]
fn closed_category_says_when_it_opens() {
    let Verdict::Deny(reason) = hours_policy().evaluate_at("https://www.fun.com/", MAIN, at(9, 0)) else {
        panic!("must be closed at 9:00")
    };
    assert!(reason.contains("entertainment") && reason.contains("14:00"), "{reason}");
}

#[test]
fn category_hours_win_over_allow_everything() {
    let p = Policy::from_json(
        r#"{"default_policy": "allow",
            "categories": {"entertainment": {"hours": "14:00-22:00", "sites": ["fun.com"]}}}"#,
    )
    .unwrap();
    assert!(denied(p.evaluate_at("https://fun.com/", MAIN, at(10, 0))));
    assert_eq!(p.evaluate_at("https://other.org/", MAIN, at(10, 0)), Verdict::Allow);
    assert_eq!(p.open_categories(at(10, 0)), Vec::<&str>::new());
    assert_eq!(p.open_categories(at(15, 0)), vec!["entertainment"]);
}

#[test]
fn rejects_bad_categories() {
    let cat = |c: &str| Policy::from_json(&format!(r#"{{"categories": {c}}}"#));
    assert!(cat(r#"{"fun": {"hours": "14-22", "sites": []}}"#).is_err());
    assert!(cat(r#"{"fun": {"hours": "14:00-14:00"}}"#).is_err());
    assert!(cat(r#"{"fun": {"hours": "25:00-26:00"}}"#).is_err());
    assert!(cat(r#"{"Fun Stuff": {"hours": "14:00-22:00"}}"#).is_err());
    assert!(cat(r#"{"fun": {"hours": "14:00-22:00", "sites": ["a.org"], "extra": 1}}"#).is_err());
    assert!(cat(r#"{"a": {"hours": "07:00-22:00", "sites": ["x.org"]}, "b": {"hours": "14:00-22:00", "sites": ["x.org"]}}"#).is_err());
    assert!(Policy::from_json(r#"{"allowed_domains": ["x.org"], "categories": {"a": {"hours": "07:00-24:00", "sites": ["x.org"]}}}"#).is_err());
    assert!(cat(r#"{"all-day": {"hours": "00:00-24:00", "sites": ["x.org"]}}"#).is_ok());
}
