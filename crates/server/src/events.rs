//! Live change notices, so every open screen refreshes the moment something
//! changes anywhere instead of on a timer.
//!
//! Every successful change publishes the names of what it touched. Clients
//! keep `GET /v1/events` open as server-sent events and reload only those
//! parts. A notice is a topic name and nothing else: no data travels this
//! way, so the stream shows nothing a client could not fetch anyway.
//!
//! Publishing happens in one middleware keyed on the path, not in each
//! handler, so a new endpoint cannot forget it. A notice too many only costs
//! a client one reload; a missing one would leave a screen stale.

use std::convert::Infallible;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use axum::extract::{Request, State};
use axum::http::Method;
use axum::middleware::Next;
use axum::response::Response;
use axum::response::sse::{Event, KeepAlive, Sse};
use futures_util::stream::{self, Stream, StreamExt as _};
use tokio::sync::{broadcast, watch};

use crate::AppState;
use crate::auth::AuthUser;

/// What changed. Clients map each topic to the screens that show it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Topic {
    /// Which activity is running.
    Activity,
    /// Stages, contests and their states.
    Schedule,
    /// Team results and staff team assignments.
    Teams,
    /// Point totals: the leaderboard.
    Scores,
    Participants,
    Churches,
    Users,
    /// The sign-up workbook loaded by an admin.
    Registrations,
}

impl Topic {
    /// Names the topic.
    /// Topic::Scores -> "scores"
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Activity => "activity",
            Self::Schedule => "schedule",
            Self::Teams => "teams",
            Self::Scores => "scores",
            Self::Participants => "participants",
            Self::Churches => "churches",
            Self::Users => "users",
            Self::Registrations => "registrations",
        }
    }

    /// Maps a POST path to what it may have changed. As narrow as each
    /// route allows: every topic sent makes open screens reload.
    /// "/v1/participants/17/points" -> [Scores]
    #[must_use]
    pub fn for_path(path: &str) -> &'static [Self] {
        use Topic::{
            Activity, Churches, Participants, Registrations, Schedule, Scores, Teams, Users,
        };
        let Some(rest) = path.strip_prefix("/v1/") else {
            return &[];
        };
        let segments: Vec<&str> = rest.split('/').collect();
        match segments.as_slice() {
            // A reset also takes back every point the activity gave.
            ["activities", _, "reset"] => &[Activity, Schedule, Teams, Scores],
            ["activities", ..] => &[Activity, Schedule],
            // Points by hand change totals only, as scans do.
            ["scans", ..] | ["participants", _, "points"] => &[Scores],
            ["team-awards"] => &[Teams, Scores],
            // An import also creates the churches it names.
            ["participants", "import"] => &[Participants, Churches, Schedule, Teams, Scores],
            // Team sizes on the schedule and the team board, names on the
            // leaderboard too.
            ["participants", ..] => &[Participants, Schedule, Teams, Scores],
            // The participant list shows church names.
            ["churches", ..] => &[Churches, Participants],
            // Deleting a contest that ran takes its points back.
            ["stages" | "contests", ..] => &[Schedule, Activity, Teams, Scores],
            ["users", ..] => &[Users, Teams],
            ["sessions", ..] => &[Users],
            ["registrations", ..] => &[Registrations],
            _ => &[],
        }
    }
}

/// How many notices a slow client may fall behind by before it is told to
/// reload everything instead.
const BACKLOG: usize = 256;

/// A comment line now and then keeps proxies and phone networks from
/// closing a quiet stream.
const KEEP_ALIVE: Duration = Duration::from_secs(20);

/// "scores" goes out at most this often. Twenty phones scanning send several
/// changes a second; each notice makes every open leaderboard and list
/// reload, so they are gathered into one, sent at the end of the window so
/// the last change is never missed.
const SCORES_EVERY: Duration = Duration::from_secs(1);

/// Fan-out of change notices to every open stream.
#[derive(Clone, Debug)]
pub struct Hub {
    tx: broadcast::Sender<Topic>,
    closing: Arc<watch::Sender<bool>>,
    /// A "scores" notice is already waiting to go out.
    scores_pending: Arc<AtomicBool>,
}

impl Default for Hub {
    /// Creates empty hub.
    /// () -> Hub with no listeners
    fn default() -> Self {
        Self {
            tx: broadcast::channel(BACKLOG).0,
            closing: Arc::new(watch::channel(false).0),
            scores_pending: Arc::new(AtomicBool::new(false)),
        }
    }
}

impl Hub {
    /// Broadcasts change notices.
    /// [Scores] -> every stream gets "scores"
    pub fn publish(&self, topics: &[Topic]) {
        for topic in topics {
            if *topic == Topic::Scores {
                self.publish_scores();
            } else {
                // An error only means nobody is listening.
                let _ = self.tx.send(*topic);
            }
        }
    }

    /// Gathers "scores" notices into one per [`SCORES_EVERY`].
    /// 7 scans within a second -> one "scores", a second later
    fn publish_scores(&self) {
        if self.scores_pending.swap(true, Ordering::AcqRel) {
            return;
        }
        let tx = self.tx.clone();
        let pending = Arc::clone(&self.scores_pending);
        tokio::spawn(async move {
            tokio::time::sleep(SCORES_EVERY).await;
            pending.store(false, Ordering::Release);
            let _ = tx.send(Topic::Scores);
        });
    }

    /// Closes all streams.
    /// 5 open streams -> 0 open streams
    pub fn close(&self) {
        self.closing.send_replace(true);
    }
}

/// Publishes committed changes.
/// POST /v1/scans ok -> notice "scores"
pub async fn publish_changes(
    State(state): State<AppState>,
    request: Request,
    next: Next,
) -> Response {
    let topics = if request.method() == Method::POST {
        Topic::for_path(request.uri().path())
    } else {
        &[]
    };
    let response = next.run(request).await;
    if response.status().is_success() {
        state.events.publish(topics);
    }
    response
}

/// Streams change events.
/// GET /v1/events -> "ready", "change: scores", ...
pub async fn stream(
    State(state): State<AppState>,
    user: Option<AuthUser>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let public_only = user.is_none();
    let rx = state.events.tx.subscribe();
    let closing = state.events.closing.subscribe();

    let ready = stream::once(async { Ok(Event::default().event("ready").data("")) });
    let changes = stream::unfold((rx, closing), move |(mut rx, mut closing)| async move {
        loop {
            let received = tokio::select! {
                r = rx.recv() => r,
                _ = closing.wait_for(|c| *c) => return None,
            };
            let name = match received {
                Ok(topic) if public_only && topic != Topic::Scores => continue,
                Ok(topic) => topic.as_str(),
                Err(broadcast::error::RecvError::Lagged(_)) => "all",
                Err(broadcast::error::RecvError::Closed) => return None,
            };
            let event = Event::default().event("change").data(name);
            return Some((Ok(event), (rx, closing)));
        }
    });

    Sse::new(ready.chain(changes)).keep_alive(KeepAlive::new().interval(KEEP_ALIVE))
}

#[cfg(test)]
mod tests {
    use super::Topic;

    #[test]
    fn each_change_names_what_it_touched() {
        assert_eq!(
            Topic::for_path("/v1/churches/4"),
            &[Topic::Churches, Topic::Participants]
        );
        assert_eq!(Topic::for_path("/v1/scans"), &[Topic::Scores]);
        assert_eq!(
            Topic::for_path("/v1/activities/3/start"),
            &[Topic::Activity, Topic::Schedule],
            "starting changes no points"
        );
        assert!(Topic::for_path("/v1/activities/3/reset").contains(&Topic::Scores));
        assert_eq!(
            Topic::for_path("/v1/participants/17/points"),
            &[Topic::Scores],
            "points by hand change totals only"
        );
        assert!(
            Topic::for_path("/v1/participants/import").contains(&Topic::Churches),
            "an import creates churches"
        );
        assert!(Topic::for_path("/v1/auth/login").is_empty());
        assert!(Topic::for_path("/health").is_empty());
    }
}
