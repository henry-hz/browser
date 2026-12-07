//! The navigation decision: given a URL, allow it, deny it, or ask the caller to
//! look something up first. Hosts covered by a site file (see `crate::sites`)
//! are decided by its rules; all others by the website lists.

use crate::config::{DefaultPolicy, Policy, now_minute};
use crate::sites::expr::{Builtin, Env};
use crate::sites::{Action, Provider, RouteMatch, Site, SiteData, host_in, render};
use url::Url;

/// Internal pages served by the browser itself (`safe://<page>`).
pub const INTERNAL_SCHEME: &str = "safe";
pub const INTERNAL_PAGES: [&str; 3] = ["start", "blocked", "timeup"];

/// Opened up only when the policy has `managed_channels`: signing in to Google
/// and running the channel in YouTube Studio.
pub const GOOGLE_SIGNIN_HOST: &str = "accounts.google.com";
pub const STUDIO_HOST: &str = "studio.youtube.com";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameKind {
    Main,
    Sub,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Allow,
    Deny(String),
    /// Decided by the channel that uploaded this video: resolve it with the
    /// `youtube` crate, then call [`Policy::evaluate_known`].
    CheckVideo(String),
    /// A channel page reached by `@handle` while the lists name channels by ID:
    /// resolve the handle to its ID, then call [`Policy::evaluate_known`]. (A
    /// handle can be renamed or taken over; the ID cannot.)
    CheckChannel(String),
}

/// What is known about a video's channel after resolving it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChannelInfo {
    /// `UC…` channel ID, when the resolver could determine it.
    pub id: Option<String>,
    /// `@handle`, lowercased, when the resolver could determine it.
    pub handle: Option<String>,
    pub title: Option<String>,
}

fn deny(reason: impl Into<String>) -> Verdict {
    Verdict::Deny(reason.into())
}

pub(crate) fn domain_matches(host: &str, domain: &str) -> bool {
    host == domain
        || (host.len() > domain.len()
            && host.ends_with(domain)
            && host.as_bytes()[host.len() - domain.len() - 1] == b'.')
}

impl Policy {
    fn domain_listed(list: &[String], host: &str) -> bool {
        list.iter().any(|d| domain_matches(host, d))
    }

    fn host_allowed(&self, host: &str, now: u16) -> bool {
        if Self::domain_listed(&self.blocked_domains, host) {
            return false;
        }
        if let Some((_, cat)) = self.category_of(host) {
            return cat.open_at(now);
        }
        match self.default_policy {
            DefaultPolicy::Allow => true,
            DefaultPolicy::Deny => Self::domain_listed(&self.allowed_domains, host),
        }
    }

    fn websites_verdict(&self, host: &str, now: u16) -> Verdict {
        if self.host_allowed(host, now) {
            Verdict::Allow
        } else if let Some((name, cat)) =
            self.category_of(host).filter(|_| !Self::domain_listed(&self.blocked_domains, host))
        {
            deny(format!("{host} is for {name} time: open {}. Come back at {}.", cat.hours_label(), cat.opens()))
        } else {
            deny(format!("{host} is not on the list of allowed websites."))
        }
    }

    /// Whether the child runs a channel of their own (see `managed_channels`).
    pub fn manages_channels(&self) -> bool {
        !self.youtube.managed_channels.is_empty()
    }

    fn channel_listed(list: &[String], info: &ChannelInfo) -> bool {
        list.iter().any(|entry| {
            info.id.as_deref() == Some(entry.as_str())
                || info.handle.as_deref().map(str::to_ascii_lowercase).as_deref()
                    == Some(entry.as_str())
        })
    }

    /// One of the child's own channels: comments are shown on its pages and videos.
    pub fn channel_managed(&self, info: &ChannelInfo) -> bool {
        Self::channel_listed(&self.youtube.managed_channels, info)
    }

    /// Decide whether `url` may be loaded into a frame of the given kind.
    pub fn evaluate(&self, url: &str, frame: FrameKind) -> Verdict {
        self.evaluate_at(url, frame, now_minute())
    }

    /// [`Policy::evaluate`] at `now`, minutes since local midnight.
    pub fn evaluate_at(&self, url: &str, frame: FrameKind, now: u16) -> Verdict {
        self.evaluate_depth(url, frame, 0, now, None)
    }

    /// The final verdict for `url` once the channel its check asked about is
    /// known: the rules run again, and the lookup named by the rule that decides
    /// judges `owner` (a URL's rules can name different lookups, e.g. one for
    /// videos and one for Shorts).
    pub fn evaluate_known(&self, url: &str, frame: FrameKind, owner: &ChannelInfo) -> Verdict {
        self.evaluate_depth(url, frame, 0, now_minute(), Some(owner))
    }

    fn evaluate_depth(&self, url: &str, frame: FrameKind, depth: u8, now: u16, owner: Option<&ChannelInfo>) -> Verdict {
        let Ok(parsed) = Url::parse(url) else {
            return deny("That address is not valid.");
        };
        match parsed.scheme() {
            "http" | "https" => {}
            INTERNAL_SCHEME => {
                let page = parsed.host_str().unwrap_or("");
                return if INTERNAL_PAGES.contains(&page) {
                    Verdict::Allow
                } else {
                    deny("Unknown internal page.")
                };
            }
            "about" if matches!(parsed.path(), "blank" | "srcdoc") => return Verdict::Allow,
            // Frames created by an already-allowed page (rich editors, players).
            "data" | "blob" if frame == FrameKind::Sub => return Verdict::Allow,
            other => return deny(format!("\"{other}:\" addresses are not allowed.")),
        }

        let host = parsed
            .host_str()
            .unwrap_or("")
            .trim_end_matches('.')
            .to_ascii_lowercase();
        if host.is_empty() {
            return deny("That address has no host.");
        }
        match self.engine.set.site_for(&host) {
            Some((i, site)) => {
                let ctx = Ctx { frame, depth, now, owner };
                self.evaluate_site(site, &self.engine.data[i], &parsed, &host, ctx)
            }
            None => self.websites_verdict(&host, now),
        }
    }

    /// The site file's rules, in order; the first that applies decides.
    fn evaluate_site(&self, site: &Site, data: &SiteData, url: &Url, host: &str, ctx: Ctx<'_>) -> Verdict {
        let Ctx { frame, depth, now, owner } = ctx;
        let m = site.route(url, host);
        // `owner` is only seen by lookups' `allow_if`: rule conditions can't name it.
        let env = SiteEnv { policy: self, data, host, captures: &m.captures, owner, own_page: false, now };
        let capture = |name: &str| m.get(name).map(str::to_string);
        for rule in &site.rules {
            let applies = (rule.hosts.is_empty() || host_in(host, &rule.hosts))
                && (rule.routes.is_empty() || m.route.is_some_and(|r| rule.routes.iter().any(|n| n == r)))
                && rule.when.as_ref().is_none_or(|w| w.eval(&env));
            if !applies {
                continue;
            }
            return match &rule.action {
                Action::Allow => Verdict::Allow,
                Action::Deny(reason) => deny(render(reason, capture)),
                Action::Websites => self.websites_verdict(host, now),
                Action::Follow(param) => {
                    let target = url.query_pairs().find(|(k, _)| k == param.as_str()).map(|(_, v)| v.into_owned());
                    match target {
                        Some(t) if depth == 0 => self.evaluate_depth(&t, frame, 1, now, owner),
                        _ => deny("That link could not be checked."),
                    }
                }
                Action::Check(name) => {
                    let lookup = &site.lookups[name];
                    match (m.get(&lookup.key), lookup.provider, owner) {
                        (None, _, _) => deny(site.otherwise.clone()),
                        // The lookup has answered: its `allow_if` decides.
                        (Some(_), _, Some(_)) if lookup.allow_if.eval(&env) => Verdict::Allow,
                        (Some(_), _, Some(info)) => {
                            let name = info.title.clone().or_else(|| info.handle.clone()).unwrap_or_else(|| "this channel".into());
                            deny(render(&lookup.deny, |_| Some(name.clone())))
                        }
                        (Some(k), Provider::YoutubeVideo, None) => Verdict::CheckVideo(k.to_string()),
                        (Some(k), Provider::YoutubeChannel, None) => Verdict::CheckChannel(k.to_string()),
                    }
                }
            };
        }
        deny(site.otherwise.clone())
    }

    /// The route and captured parts of `url`, if a site file covers it.
    pub fn route_of(&self, url: &Url) -> Option<RouteMatch<'_>> {
        let host = url.host_str()?.trim_end_matches('.').to_ascii_lowercase();
        let (_, site) = self.engine.set.site_for(&host)?;
        Some(site.route(url, &host))
    }

    /// What to change on an allowed page of a site: built-in scripts to run and
    /// CSS selectors to hide. `None` when no site file covers the page.
    pub fn page_tweaks(&self, url: &str, own_channel_page: bool) -> Option<Tweaks> {
        let url = Url::parse(url).ok().filter(|u| u.scheme() == "https" || u.scheme() == "http")?;
        let host = url.host_str()?.trim_end_matches('.').to_ascii_lowercase();
        let (i, site) = self.engine.set.site_for(&host)?;
        if host_in(&host, &site.skip_hosts) {
            return None;
        }
        let m = site.route(&url, &host);
        let env = SiteEnv {
            policy: self,
            data: &self.engine.data[i],
            host: &host,
            captures: &m.captures,
            owner: None,
            own_page: own_channel_page,
            now: now_minute(),
        };
        let on = |w: &Option<crate::sites::expr::Expr>| w.as_ref().is_none_or(|w| w.eval(&env));
        Some(Tweaks {
            scripts: site.scripts.iter().filter(|(_, w)| on(w)).map(|(n, _)| n.clone()).collect(),
            hide: site.hide.iter().filter(|(w, _)| on(w)).flat_map(|(_, css)| css.iter().cloned()).collect(),
        })
    }
}

/// What one evaluation is about, besides the URL.
#[derive(Clone, Copy)]
struct Ctx<'a> {
    frame: FrameKind,
    /// Redirects followed so far (only one is).
    depth: u8,
    /// Minutes since local midnight, for category hours.
    now: u16,
    /// The channel a lookup found, when evaluating again with it known.
    owner: Option<&'a ChannelInfo>,
}

/// Changes to an allowed page, from its site file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tweaks {
    /// Names from [`crate::sites::SCRIPTS`].
    pub scripts: Vec<String>,
    /// CSS selectors to hide.
    pub hide: Vec<String>,
}

/// What a site file's conditions see.
struct SiteEnv<'a> {
    policy: &'a Policy,
    data: &'a SiteData,
    host: &'a str,
    captures: &'a [(String, String)],
    owner: Option<&'a ChannelInfo>,
    own_page: bool,
    /// Minutes since local midnight, for category hours.
    now: u16,
}

impl Env for SiteEnv<'_> {
    fn flag(&self, name: &str) -> bool {
        self.data.flags.get(name).copied().unwrap_or(false)
    }

    fn list(&self, name: &str) -> &[String] {
        self.data.lists.get(name).map(Vec::as_slice).unwrap_or(&[])
    }

    fn values(&self, name: &str) -> Vec<String> {
        match (name, self.owner) {
            ("owner", Some(o)) => o.id.iter().cloned().chain(o.handle.as_deref().map(str::to_ascii_lowercase)).collect(),
            _ => self.captures.iter().filter(|(k, _)| k == name).map(|(_, v)| v.clone()).collect(),
        }
    }

    fn builtin(&self, b: Builtin) -> bool {
        match b {
            Builtin::HostAllowed => self.policy.host_allowed(self.host, self.now),
            Builtin::HostBlocked => Policy::domain_listed(&self.policy.blocked_domains, self.host),
            Builtin::OwnChannelPage => self.own_page,
        }
    }
}
