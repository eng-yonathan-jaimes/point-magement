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
        }
    }

    /// Maps path topics.
    /// "/v1/scans" -> [Activity, Scores]
    #[must_use]
    pub fn for_path(path: &str) -> &'static [Self] {
        use Topic::{Activity, Churches, Participants, Schedule, Scores, Teams, Users};
        let Some(rest) = path.strip_prefix("/v1/") else {
            return &[];
        };
        match rest.split('/').next().unwrap_or("") {
            "activities" => &[Activity, Schedule, Teams, Scores],
            "scans" => &[Scores],
            "team-awards" => &[Teams, Scores],
            // Team sizes on the schedule and the team board, names on the
            // leaderboard too.
            "participants" => &[Participants, Schedule, Teams, Scores],
            // The participant list shows church names.
            "churches" => &[Churches, Participants],
            // Deleting a contest that ran takes its points back.
            "stages" | "contests" => &[Schedule, Activity, Teams, Scores],
            "users" => &[Users, Teams],
            "sessions" => &[Users],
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

/// Fan-out of change notices to every open stream.
#[derive(Clone, Debug)]
pub struct Hub {
    tx: broadcast::Sender<Topic>,
    closing: Arc<watch::Sender<bool>>,
}

impl Default for Hub {
    /// Creates empty hub.
    /// () -> Hub with no listeners
    fn default() -> Self {
        Self {
            tx: broadcast::channel(BACKLOG).0,
            closing: Arc::new(watch::channel(false).0),
        }
    }
}

impl Hub {
    /// Broadcasts change notices.
    /// [Scores] -> every stream gets "scores"
    pub fn publish(&self, topics: &[Topic]) {
        for topic in topics {
            // An error only means nobody is listening.
            let _ = self.tx.send(*topic);
        }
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
        assert!(Topic::for_path("/v1/activities/3/start").contains(&Topic::Activity));
        assert!(Topic::for_path("/v1/auth/login").is_empty());
        assert!(Topic::for_path("/health").is_empty());
    }
}
