use policy::sites::SiteSet;
use policy::sites::check::{offline, verdict_word};
use policy::{FrameKind, Policy, Tweaks, Verdict};
use std::path::PathBuf;
use std::sync::Arc;

const MAIN: FrameKind = FrameKind::Main;

/// A fresh folder with the given site files, removed when dropped.
struct Dir(PathBuf);

impl Dir {
    fn new(tag: &str, files: &[(&str, &str)]) -> Dir {
        let d = std::env::temp_dir().join(format!("safe-browser-sites-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        for (name, text) in files {
            std::fs::write(d.join(name), text).unwrap();
        }
        Dir(d)
    }

    fn load(&self) -> Result<Arc<SiteSet>, String> {
        SiteSet::load(Some(&self.0)).map(Arc::new).map_err(|e| e.to_string())
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn built_in_site_files_pass_their_own_cases() {
    let set = SiteSet::builtin().expect("built-in site files are valid");
    let mut checked = 0;
    for site in set.sites.iter().filter(|s| s.tests.is_some()) {
        for o in offline(&set, &site.name).expect("test policy is valid") {
            assert!(o.ok, "{}: {} expected {}, got {:?}", site.name, o.case.url, o.case.expect, o.got);
            checked += 1;
        }
    }
    assert!(checked >= 10, "the youtube cases ran");
}

const WIKI: &str = r##"
site: wiki
hosts: [wikipedia.org]
flags: [allow_editing]
lists: [blocked_titles]
captures:
  title: { pattern: ".+", lowercase: true }
routes:
  edit: ["/w/index.php?action=edit"]
  article: ["/wiki/{title}"]
rules:
  - route: edit
    when: not allow_editing
    deny: Editing is turned off.
  - when: not host_allowed
    deny: Wikipedia is not allowed.
  - route: article
    when: title in blocked_titles
    deny: The article "{title}" is blocked.
  - route: article
    allow: true
otherwise: Only articles.
page:
  hide:
    - when: not allow_editing
      css: ["#ca-edit"]
"##;

#[test]
fn any_site_can_have_a_file_with_settings_in_policy_sites() {
    let dir = Dir::new("wiki", &[("wiki.yaml", WIKI)]);
    let set = dir.load().expect("valid site file");
    let p = Policy::parse(
        r#"{"allowed_domains": ["wikipedia.org"], "sites": {"wiki": {"blocked_titles": [" Gambling "]}}}"#,
        set.clone(),
    )
    .expect("valid policy");
    assert_eq!(p.evaluate("https://en.wikipedia.org/wiki/Rust", MAIN), Verdict::Allow);
    assert!(matches!(p.evaluate("https://en.wikipedia.org/w/index.php?title=Rust&action=edit", MAIN), Verdict::Deny(r) if r == "Editing is turned off."));
    assert!(matches!(p.evaluate("https://en.wikipedia.org/wiki/GAMBLING", MAIN), Verdict::Deny(r) if r == "The article \"gambling\" is blocked."));
    assert!(matches!(p.evaluate("https://en.wikipedia.org/", MAIN), Verdict::Deny(r) if r == "Only articles."));
    assert_eq!(
        p.page_tweaks("https://en.wikipedia.org/wiki/Rust", false),
        Some(Tweaks { scripts: vec![], hide: vec!["#ca-edit".into()] })
    );
    // Settings must match what the file declares.
    assert!(Policy::parse(r#"{"sites": {"wiki": {"blocked_titles": "x"}}}"#, set.clone()).is_err());
    assert!(Policy::parse(r#"{"sites": {"wiki": {"typo": true}}}"#, set.clone()).is_err());
    assert!(Policy::parse(r#"{"sites": {"nosuchsite": {}}}"#, set).is_err());
    // Other hosts are untouched by it, and YouTube still comes from the built-in file.
    assert!(matches!(p.evaluate("https://example.org/", MAIN), Verdict::Deny(_)));
    assert!(matches!(p.evaluate("https://www.youtube.com/", MAIN), Verdict::Deny(_)));
}

#[test]
fn a_file_in_the_sites_folder_replaces_the_built_in_one() {
    let edited = include_str!("../../../config/sites/youtube.yaml")
        .replace("deny: YouTube Shorts are turned off.", "deny: No Shorts here.");
    let dir = Dir::new("override", &[("youtube.yaml", &edited)]);
    let set = dir.load().expect("valid");
    assert!(set.site("youtube").unwrap().origin.ends_with("youtube.yaml"));
    let p = Policy::parse(r#"{"youtube": {"allowed_channels": ["@good"]}}"#, set).unwrap();
    assert!(matches!(p.evaluate("https://www.youtube.com/shorts/dQw4w9WgXcQ", MAIN), Verdict::Deny(r) if r == "No Shorts here."));
    // Through Policy::load, from the folder next to the policy file.
    std::fs::write(dir.0.join("policy.json"), r#"{"youtube": {"allowed_channels": ["@good"]}}"#).unwrap();
    let sites = dir.0.join("sites");
    std::fs::create_dir_all(&sites).unwrap();
    std::fs::write(sites.join("youtube.yaml"), &edited).unwrap();
    let p = Policy::load(&dir.0.join("policy.json")).unwrap();
    assert!(matches!(p.evaluate("https://www.youtube.com/shorts/dQw4w9WgXcQ", MAIN), Verdict::Deny(r) if r == "No Shorts here."));
}

#[test]
fn mistakes_in_site_files_are_reported_with_where() {
    let bad = |from: &str, to: &str| {
        let text = include_str!("../../../config/sites/youtube.yaml").replacen(from, to, 1);
        let dir = Dir::new("bad", &[("youtube.yaml", &text)]);
        dir.load().expect_err("must be rejected")
    };
    let e = bad("when: not allow_shorts", "when: not alow_shorts");
    assert!(e.contains("alow_shorts") && e.contains("rule"), "{e}");
    assert!(bad("route: playlist", "route: playlists").contains("\"playlists\" is not in `routes`"));
    assert!(bad("check: video", "check: videos").contains("not in `lookups`"));
    assert!(bad("[A-Za-z0-9_-]{11}", "[A-Za-z0-9_-{11}").contains("captures.video"));
    assert!(bad("/watch?v={video}", "/watch?v={vid}").contains("{vid}"));
    assert!(bad("- use: nav_lock", "- use: evil_script").contains("unknown script"));
    assert!(bad("- ytd-reel-shelf-renderer", "- \"x } body {\"").contains("not a CSS selector"));
    assert!(bad("flags: [allow_search,", "flags: [allow_serch,").contains("allow_serch"));
    assert!(bad("otherwise:", "otherwize:").contains("otherwize"));
    assert!(bad("expect: allow", "expect: maybe").contains("tests case"));
    // A broken file makes the whole policy fail to load (the browser then keeps
    // the previous rules, or locks down at start).
    let dir = Dir::new("badload", &[("policy.json", "{}")]);
    std::fs::create_dir_all(dir.0.join("sites")).unwrap();
    std::fs::write(dir.0.join("sites/youtube.yaml"), "site: youtube\nhosts: [").unwrap();
    assert!(Policy::load(&dir.0.join("policy.json")).is_err());
}

#[test]
fn page_tweaks_follow_the_settings() {
    let p = Policy::from_json(r#"{"youtube": {"allowed_channels": ["@good"], "allow_shorts": true}}"#).unwrap();
    let t = p.page_tweaks("https://www.youtube.com/watch?v=dQw4w9WgXcQ", false).unwrap();
    assert_eq!(t.scripts, vec!["nav_lock", "hd_video"]);
    assert!(t.hide.contains(&"#comments".to_string()));
    assert!(!t.hide.contains(&"ytd-reel-shelf-renderer".to_string()), "shorts allowed");
    assert!(t.hide.contains(&"ytd-mini-guide-entry-renderer[aria-label=\"Shorts\"]".to_string()), "but not the Shorts feed");
    let own = p.page_tweaks("https://www.youtube.com/watch?v=dQw4w9WgXcQ", true).unwrap();
    assert!(!own.hide.contains(&"#comments".to_string()), "comments on the child's own channel");
    // Comments on: shown on every channel, not only the child's own.
    let on = Policy::from_json(r#"{"youtube": {"allowed_channels": ["@good"], "managed_channels": ["@mine"], "allow_comments": true}}"#).unwrap();
    let hidden = on.page_tweaks("https://www.youtube.com/watch?v=dQw4w9WgXcQ", false).unwrap().hide;
    assert!(!hidden.iter().any(|h| h.contains("comment")), "comments on an approved channel");
    // Shorts off: hidden, except on the child's own channel, where only other
    // channels' suggestions (recommendations, the Shorts feed) stay hidden.
    let off = Policy::from_json(r#"{"youtube": {"allowed_channels": ["@good"], "managed_channels": ["@mine"]}}"#).unwrap();
    let theirs = off.page_tweaks("https://www.youtube.com/@good/shorts", false).unwrap().hide;
    assert!(theirs.contains(&"yt-tab-shape[tab-title=\"Shorts\"]".to_string()));
    assert!(theirs.contains(&"a[href^=\"/shorts\"]".to_string()));
    let mine = off.page_tweaks("https://www.youtube.com/@mine/shorts", true).unwrap().hide;
    for shown in ["yt-tab-shape[tab-title=\"Shorts\"]", "a[href^=\"/shorts\"]", "ytd-reel-shelf-renderer", "#comments"] {
        assert!(!mine.contains(&shown.to_string()), "{shown} is shown on the child's own channel");
    }
    for hidden in ["#related", ".ytp-endscreen-content", "ytd-mini-guide-entry-renderer[aria-label=\"Shorts\"]"] {
        assert!(mine.contains(&hidden.to_string()), "{hidden} stays hidden on the child's own channel");
    }
    assert_eq!(p.page_tweaks("https://studio.youtube.com/", false), None);
    assert_eq!(p.page_tweaks("https://en.wikipedia.org/", false), None);
    // Without channel lists there is no navigation lock; HD is always asked for.
    let open = Policy::from_json(r#"{"allowed_domains": ["youtube.com"]}"#).unwrap();
    assert_eq!(open.page_tweaks("https://www.youtube.com/", false).unwrap().scripts, vec!["hd_video"]);
}

#[test]
fn verdict_words() {
    assert_eq!(verdict_word(&Verdict::Allow), "allow");
    assert_eq!(verdict_word(&Verdict::CheckVideo("x".into())), "check");
}
