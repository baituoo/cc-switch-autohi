//! The status preview and the actual switch share this policy. Only the latter
//! performs live quota requests. Never use a cached response to switch accounts.
use super::*;
use futures::{stream, StreamExt};
use std::collections::HashSet;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Card {
    pub account: String,
    pub provider: String,
}

#[derive(Default)]
pub(super) struct Pool {
    pub current: Option<String>,
    cards: Vec<Card>,
}

impl Pool {
    pub fn read(s: &Scheduler) -> Result<Self, ()> {
        if !app_enabled(&AppType::Codex) || crate::mode::current::is_proxy(&AppType::Codex) {
            return Ok(Self::default());
        }
        let state = s.2.try_state::<AppState>().ok_or(())?;
        let current = ProviderService::current(&state, AppType::Codex).map_err(|_| ())?;
        let providers = state
            .db
            .get_all_providers(&AppType::Codex)
            .map_err(|_| ())?;
        let cards = providers
            .values()
            .filter(|p| p.category.as_deref() == Some("official"))
            .filter_map(|p| {
                Some(Card {
                    account: ProviderService::managed_codex_oauth_account_id(p)?,
                    provider: p.id.clone(),
                })
            })
            .collect();
        Ok(Self::from_cards(&current, cards))
    }

    pub(super) fn from_cards(current: &str, mut cards: Vec<Card>) -> Self {
        let Some(pos) = cards.iter().position(|c| c.provider == current) else {
            return Self::default();
        };
        let account = cards[pos].account.clone();
        let len = cards.len();
        cards.rotate_left((pos + 1) % len);
        let mut seen = HashSet::new();
        cards.retain(|c| c.account != account && seen.insert(c.account.clone()));
        Self {
            current: Some(account),
            cards,
        }
    }

    pub fn candidates(&self, timers: &Timers, valid: &HashSet<String>) -> Vec<Card> {
        self.cards
            .iter()
            .filter(|c| {
                valid.contains(&c.account)
                    && timers.get(&c.account).is_some_and(|t| t.options.rotate)
            })
            .cloned()
            .collect()
    }

    pub fn still_eligible(
        &self,
        source: &str,
        target: &Target,
        timers: &Timers,
        valid: &HashSet<String>,
    ) -> bool {
        self.current.as_deref() == Some(source)
            && valid.contains(source)
            && timers.get(source).is_some_and(|t| t.options.rotate)
            && self
                .candidates(timers, valid)
                .iter()
                .any(|c| c.account == target.account && c.provider == target.provider)
    }
}

pub(super) async fn valid_accounts(m: &CodexOAuthManager) -> HashSet<String> {
    m.list_accounts()
        .await
        .into_iter()
        .filter(|a| !a.reauth_required)
        .map(|a| a.id)
        .collect()
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq)]
pub(super) struct Quota {
    pub five_used: f64,
    pub week_used: f64,
    pub resets_at: Option<i64>,
}

impl Quota {
    pub fn read(q: &SubscriptionQuota) -> Option<Self> {
        if !q.success {
            return None;
        }
        let five = q.tiers.iter().find(|t| t.name == "five_hour")?;
        let week = q.tiers.iter().find(|t| t.name == "seven_day")?;
        if ![five.utilization, week.utilization]
            .iter()
            .all(|v| v.is_finite() && *v >= 0.)
        {
            return None;
        }
        Some(Self {
            five_used: five.utilization,
            week_used: week.utilization,
            resets_at: five
                .resets_at
                .as_deref()
                .and_then(|v| DateTime::parse_from_rfc3339(v).ok())
                .map(|v| v.timestamp()),
        })
    }

    pub fn cached(q: &SubscriptionQuota, now: i64) -> Option<Self> {
        // AutoHi checks participating accounts at least every 90s while idle.
        let age = now - q.queried_at?.div_euclid(1000);
        let quota = Self::read(q)?;
        ((0..=180).contains(&age) && quota.resets_at.is_none_or(|end| end > now)).then_some(quota)
    }

    pub fn exhausted(self) -> bool {
        self.five_used >= 100.0 || self.week_used >= 100.0
    }
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub(super) struct Target {
    pub account: String,
    #[serde(skip)]
    pub provider: String,
    pub quota: Quota,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Miss {
    NoCandidates,
    Unavailable,
    Exhausted,
}

pub(super) fn choose(responses: Vec<(Card, Option<Quota>)>, now: i64) -> Result<Target, Miss> {
    if responses.is_empty() {
        return Err(Miss::NoCandidates);
    }
    let missing = responses.iter().any(|(_, q)| q.is_none());
    responses
        .into_iter()
        .filter_map(|(card, quota)| {
            let mut quota = quota?;
            if quota.exhausted() {
                return None;
            }
            // Missing or expired timestamps carry no urgency. The ten-second
            // send grace period belongs to the timer, never to this ranking.
            quota.resets_at = quota.resets_at.filter(|end| *end > now);
            Some(Target {
                account: card.account,
                provider: card.provider,
                quota,
            })
        })
        // min_by keeps the first equal item, i.e. circular provider order.
        .min_by(|a, b| {
            let (a, b) = (a.quota, b.quota);
            a.five_used
                .total_cmp(&b.five_used)
                .then_with(|| {
                    a.resets_at
                        .unwrap_or(i64::MAX)
                        .cmp(&b.resets_at.unwrap_or(i64::MAX))
                })
                .then_with(|| a.week_used.total_cmp(&b.week_used))
        })
        .ok_or(if missing {
            Miss::Unavailable
        } else {
            Miss::Exhausted
        })
}

pub(super) async fn query(s: &Scheduler, m: &CodexOAuthManager, id: &str) -> Option<Quota> {
    let response = query_codex_oauth_quota_for(m, id).await.ok()?;
    let quota = Quota::read(&response);
    if let Some(state) = s.2.try_state::<AppState>() {
        state.usage_cache.put_codex_oauth(id.to_owned(), response);
    }
    quota
}

pub(super) async fn select(
    s: &Scheduler,
    m: &CodexOAuthManager,
    cards: Vec<Card>,
) -> Result<Target, Miss> {
    // Bounded parallelism, with deterministic ties even if responses arrive
    // out of order. One failed account must not block a healthy alternative.
    let responses = stream::iter(cards)
        .map(|card| async move {
            let quota = query(s, m, &card.account).await;
            (card, quota)
        })
        .buffered(3)
        .collect()
        .await;
    choose(responses, Utc::now().timestamp())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::subscription::QuotaTier;

    const NOW: i64 = 1_800_000_000;

    fn card(id: &str) -> Card {
        Card {
            account: id.into(),
            provider: format!("card-{id}"),
        }
    }
    fn entry(id: &str, five: f64, week: f64, minutes: i64) -> (Card, Option<Quota>) {
        (
            card(id),
            Some(Quota {
                five_used: five,
                week_used: week,
                resets_at: Some(NOW + minutes * 60),
            }),
        )
    }
    fn response() -> SubscriptionQuota {
        let mut q = SubscriptionQuota::not_found("codex_oauth");
        q.success = true;
        q.queried_at = Some(NOW * 1000);
        q.tiers = ["seven_day", "five_hour"]
            .into_iter()
            .map(|name| QuotaTier {
                name: name.into(),
                utilization: 0.0,
                resets_at: Some("2027-01-15T16:21:00+08:00".into()),
                pace_window: Default::default(),
                used_value_usd: None,
                max_value_usd: None,
            })
            .collect();
        q
    }

    #[test]
    fn full_accounts_prefer_the_21_minute_reset_in_either_order() {
        let soon = entry("bottom", 0., 0., 21);
        let later = entry("middle", 0., 0., 168);
        let expected = Target {
            account: "bottom".into(),
            provider: "card-bottom".into(),
            quota: soon.1.unwrap(),
        };
        assert_eq!(
            choose(vec![later.clone(), soon.clone()], NOW).unwrap(),
            expected
        );
        assert_eq!(choose(vec![soon, later], NOW).unwrap(), expected);
    }

    #[test]
    fn prioritize_five_hour_headroom_then_reset_then_week_then_circular_order() {
        let best = |rows| choose(rows, NOW).unwrap().account;
        assert_eq!(
            best(vec![entry("soon", 1., 0., 1), entry("full", 0., 30., 130)]),
            "full"
        );
        assert_eq!(
            best(vec![entry("later", 3., 0., 2), entry("soon", 3., 80., 1)]),
            "soon"
        );
        assert_eq!(
            best(vec![entry("low", 3., 90., 2), entry("high", 3., 2., 2)]),
            "high"
        );
        assert_eq!(
            best(vec![entry("z", 3., 10., 2), entry("a", 3., 10., 2)]),
            "z"
        );
    }

    #[test]
    fn invalid_or_old_times_never_win_on_urgency() {
        let mut missing = entry("missing", 0., 0., 0);
        missing.1.as_mut().unwrap().resets_at = None;
        for unknown in [
            missing,
            entry("expired", 0., 0., -15),
            entry("now", 0., 0., 0),
        ] {
            assert_eq!(
                choose(vec![unknown.clone(), entry("known", 0., 1., 123)], NOW)
                    .unwrap()
                    .account,
                "known"
            );
            assert_eq!(choose(vec![unknown], NOW).unwrap().quota.resets_at, None);
        }
    }

    #[test]
    fn skip_failures_and_either_exhausted_window_even_if_reset_is_imminent() {
        assert_eq!(choose(vec![], NOW), Err(Miss::NoCandidates));
        let mut rows = vec![entry("week", 0., 100., 1), entry("five", 100., 0., 1)];
        assert_eq!(choose(rows.clone(), NOW), Err(Miss::Exhausted));
        rows.push((card("failed"), None));
        assert_eq!(choose(rows.clone(), NOW), Err(Miss::Unavailable));
        rows.push(entry("ok", 99., 99., 150));
        assert_eq!(choose(rows, NOW).unwrap().account, "ok");
    }

    #[test]
    fn raw_five_hour_reset_and_preview_freshness_are_independent_of_send_grace() {
        let mut q = response();
        let end = NOW + 1260;
        q.tiers[0].resets_at = None;
        assert_eq!(Quota::read(&q).unwrap().resets_at, Some(end));
        assert!(Quota::cached(&q, NOW + 180).is_some());
        assert!(Quota::cached(&q, NOW + 181).is_none());
        q.queried_at = Some((end - 5) * 1000);
        assert!(Quota::cached(&q, end).is_none());
        q.tiers[1].resets_at = Some("not-a-time".into());
        assert_eq!(Quota::read(&q).unwrap().resets_at, None);
        for invalid in [-1., f64::NAN, f64::INFINITY] {
            q.tiers[0].utilization = invalid;
            assert!(Quota::read(&q).is_none());
        }
        q.tiers[0].utilization = 100.1;
        assert!(Quota::read(&q).unwrap().exhausted());
        q.tiers[0].utilization = 0.;
        q.success = false;
        assert!(Quota::read(&q).is_none());
        q.success = true;
        q.tiers.pop();
        assert!(Quota::read(&q).is_none());
    }

    #[test]
    fn deduplicate_official_bindings_and_revalidate_manual_changes() {
        let mut duplicate = card("a");
        duplicate.provider = "second-a".into();
        let cards = vec![
            card("a"),
            card("b"),
            card("c"),
            card("d"),
            card("e"),
            duplicate,
        ];
        let pool = Pool::from_cards("card-b", cards.clone());
        let mut timers = Timers::new();
        for c in &cards {
            timers.entry(c.account.clone()).or_default().options.rotate = c.account != "d";
        }
        let mut valid: HashSet<_> = ["a", "b", "c", "d"].map(String::from).into_iter().collect();
        let choices = pool.candidates(&timers, &valid);
        assert_eq!(choices.len(), 2);
        assert_eq!(choices[0], card("c"));
        assert_eq!(choices[1].provider, "second-a");
        let target = choose(vec![entry("c", 0., 0., 2)], NOW).unwrap();
        assert!(pool.still_eligible("b", &target, &timers, &valid));
        assert!(!Pool::from_cards("card-a", cards.clone())
            .still_eligible("b", &target, &timers, &valid));
        assert!(!Pool::from_cards("other", cards).still_eligible("b", &target, &timers, &valid));
        let mut rebound = target.clone();
        rebound.provider = "old-card".into();
        assert!(!pool.still_eligible("b", &rebound, &timers, &valid));
        timers.get_mut("c").unwrap().options.rotate = false;
        assert!(!pool.still_eligible("b", &target, &timers, &valid));
        timers.get_mut("c").unwrap().options.rotate = true;
        valid.remove("c");
        assert!(!pool.still_eligible("b", &target, &timers, &valid));
    }
}
