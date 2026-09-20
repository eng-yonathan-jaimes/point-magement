//! Wire format and sync engine.
//!
//! The fake server here is not a mock of the real one. It is a second,
//! deliberately naive implementation of the same rules, so a bug that lives
//! in the real server's SQL has somewhere to show up as a disagreement.

use std::collections::HashMap;

use pm_core::domain::{Command, admit};
use pm_core::event::{Event, EventId, SequencedEvent};
use pm_core::store::EventStore;
use pm_core::wire::{
    self, PullRequest, PullResponse, PushRequest, PushResponse, RejectCode, Rejection,
};
use pm_core::{Ledger, MemberId, Seq, SqliteStore, SyncEngine, decide};

// ------------------------------------------------------------ wire format

#[test]
fn push_request_survives_a_round_trip() {
    let device = pm_core::DeviceId::new();
    let member = MemberId::new();

    let original = PushRequest {
        device,
        events: vec![
            Event::new(
                member,
                device,
                pm_core::EventBody::MemberRegistered {
                    display_name: "Ada".to_owned(),
                    external_ref: Some("crm-4417".to_owned()),
                },
            ),
            Event::new(
                member,
                device,
                pm_core::EventBody::PointsEarned {
                    amount: 250,
                    reason: "purchase".to_owned(),
                },
            ),
        ],
    };

    let bytes = wire::encode("PushRequest", &original).expect("encode");
    let decoded: PushRequest = wire::decode("PushRequest", &bytes).expect("decode");

    assert_eq!(original, decoded);
}

#[test]
fn pull_response_survives_a_round_trip() {
    let device = pm_core::DeviceId::new();
    let member = MemberId::new();

    let original = PullResponse {
        events: vec![SequencedEvent {
            seq: Seq(7),
            event: Event::new(
                member,
                device,
                pm_core::EventBody::PointsAdjusted {
                    delta: -15,
                    reason: "till miscount".to_owned(),
                },
            ),
        }],
        watermark: Seq(9),
        more: true,
    };

    let bytes = wire::encode("PullResponse", &original).expect("encode");
    let decoded: PullResponse = wire::decode("PullResponse", &bytes).expect("decode");

    assert_eq!(original, decoded);
}

#[test]
fn named_encoding_tolerates_field_reordering() {
    // Named fields are the reason a client built against an older struct
    // layout still reads a newer server's response. Prove the encoding is
    // actually named by checking a field name appears in the bytes.
    let req = PullRequest {
        after: Seq(3),
        limit: 100,
    };
    let bytes = wire::encode("PullRequest", &req).expect("encode");
    let as_text = String::from_utf8_lossy(&bytes);

    assert!(
        as_text.contains("after") && as_text.contains("limit"),
        "expected field names in the MessagePack payload"
    );
}

#[test]
fn decoding_rubbish_is_an_error_not_a_panic() {
    let err = wire::decode::<PushRequest>("PushRequest", &[0xc1, 0x00, 0xff]).unwrap_err();
    assert!(matches!(err, pm_core::Error::Decode { .. }));
}

// ----------------------------------------------------------- a fake server

/// Minimal in-memory server implementing the same acceptance rules.
#[derive(Default)]
struct FakeServer {
    log: Vec<SequencedEvent>,
    seen: HashMap<EventId, Seq>,
    ledger: Ledger,
}

impl FakeServer {
    fn watermark(&self) -> Seq {
        self.log.last().map_or(Seq::ORIGIN, |e| e.seq)
    }

    fn push(&mut self, req: &PushRequest) -> PushResponse {
        let mut accepted = Vec::new();
        let mut duplicates = Vec::new();
        let mut rejected = Vec::new();

        for event in &req.events {
            if self.seen.contains_key(&event.id) {
                duplicates.push(event.id);
                continue;
            }

            if let Err(e) = admit(&self.ledger, event) {
                rejected.push(Rejection {
                    event: event.id,
                    code: match e {
                        pm_core::Error::UnknownStream { .. } => RejectCode::UnknownMember,
                        pm_core::Error::InsufficientPoints { .. } => {
                            RejectCode::ConflictsWithServerState
                        }
                        _ => RejectCode::Malformed,
                    },
                    detail: e.to_string(),
                });
                continue;
            }

            let seq = self.watermark().next();
            self.ledger.apply(event).expect("fold");
            self.log.push(SequencedEvent {
                seq,
                event: event.clone(),
            });
            self.seen.insert(event.id, seq);
            accepted.push(event.id);
        }

        PushResponse {
            accepted,
            duplicates,
            rejected,
            watermark: self.watermark(),
        }
    }

    fn pull(&self, req: &PullRequest) -> PullResponse {
        let events: Vec<_> = self
            .log
            .iter()
            .filter(|e| e.seq > req.after)
            .take(req.limit as usize)
            .cloned()
            .collect();

        let more = events
            .last()
            .is_some_and(|last| last.seq < self.watermark());

        PullResponse {
            events,
            watermark: self.watermark(),
            more,
        }
    }
}

fn client() -> SyncEngine<SqliteStore> {
    SyncEngine::new(SqliteStore::open_in_memory().expect("store"))
}

fn run(engine: &mut SyncEngine<SqliteStore>, cmd: Command) -> Event {
    let device = engine.store().device();
    let ledger = engine.store().ledger().expect("ledger");
    let event = decide(&ledger, device, cmd).expect("command accepted");
    engine.store_mut().append_local(&event).expect("append");
    event
}

/// Push everything queued, then pull until caught up.
fn sync(engine: &mut SyncEngine<SqliteStore>, server: &mut FakeServer) -> Vec<Rejection> {
    let mut rejections = Vec::new();

    if let Some(req) = engine.next_push().expect("next push") {
        let resp = server.push(&req);
        rejections = engine.on_push_response(&resp).expect("fold push").rejected;
    }

    loop {
        let req = engine.next_pull().expect("next pull");
        let resp = server.pull(&req);
        let outcome = engine.on_pull_response(&resp).expect("fold pull");
        if !outcome.more {
            break;
        }
    }

    rejections
}

// ----------------------------------------------------------------- the tests

#[test]
fn a_single_client_round_trips_through_the_server() {
    let mut c = client();
    let mut server = FakeServer::default();

    let member = run(
        &mut c,
        Command::Register {
            display_name: "Ada".to_owned(),
            external_ref: None,
        },
    )
    .member;

    run(
        &mut c,
        Command::Earn {
            member,
            amount: 40,
            reason: "purchase".to_owned(),
        },
    );

    assert!(c.has_pending().unwrap());

    let rejections = sync(&mut c, &mut server);

    assert!(rejections.is_empty());
    assert!(!c.has_pending().unwrap(), "everything was acknowledged");
    assert_eq!(c.store().watermark().unwrap(), Seq(2));
    assert_eq!(server.ledger.balance(member), 40);
}

#[test]
fn two_devices_converge_on_the_same_balance() {
    let mut a = client();
    let mut b = client();
    let mut server = FakeServer::default();

    let member = run(
        &mut a,
        Command::Register {
            display_name: "Ada".to_owned(),
            external_ref: None,
        },
    )
    .member;
    run(
        &mut a,
        Command::Earn {
            member,
            amount: 100,
            reason: "purchase".to_owned(),
        },
    );
    sync(&mut a, &mut server);

    // B learns about the member before it can act on it.
    sync(&mut b, &mut server);
    assert_eq!(b.store().ledger().unwrap().balance(member), 100);

    run(
        &mut b,
        Command::Spend {
            member,
            amount: 30,
            reason: "reward".to_owned(),
        },
    );
    sync(&mut b, &mut server);
    sync(&mut a, &mut server);

    assert_eq!(a.store().ledger().unwrap().balance(member), 70);
    assert_eq!(b.store().ledger().unwrap().balance(member), 70);
    assert_eq!(server.ledger.balance(member), 70);
}

/// The case the whole design exists for: two tills spend the same points
/// while offline. Exactly one wins, and the loser is told.
#[test]
fn concurrent_offline_spends_resolve_with_one_rejection() {
    let mut a = client();
    let mut b = client();
    let mut server = FakeServer::default();

    let member = run(
        &mut a,
        Command::Register {
            display_name: "Ada".to_owned(),
            external_ref: None,
        },
    )
    .member;
    run(
        &mut a,
        Command::Earn {
            member,
            amount: 50,
            reason: "purchase".to_owned(),
        },
    );
    sync(&mut a, &mut server);
    sync(&mut b, &mut server);

    // Both go offline and each spends the whole balance.
    run(
        &mut a,
        Command::Spend {
            member,
            amount: 50,
            reason: "reward at till A".to_owned(),
        },
    );
    run(
        &mut b,
        Command::Spend {
            member,
            amount: 50,
            reason: "reward at till B".to_owned(),
        },
    );

    let a_rejections = sync(&mut a, &mut server);
    let b_rejections = sync(&mut b, &mut server);

    assert!(
        a_rejections.is_empty(),
        "the first to reach the server wins"
    );
    assert_eq!(b_rejections.len(), 1, "the second must be told it lost");
    assert_eq!(
        b_rejections[0].code,
        RejectCode::ConflictsWithServerState,
        "and told why, so the operator can re-run the sale"
    );

    sync(&mut a, &mut server);

    assert_eq!(server.ledger.balance(member), 0);
    assert_eq!(a.store().ledger().unwrap().balance(member), 0);
    assert_eq!(
        b.store().ledger().unwrap().balance(member),
        0,
        "the losing device must converge, not keep its optimistic -50"
    );
    assert!(!b.has_pending().unwrap());
}

#[test]
fn a_replayed_push_is_reported_as_duplicate_not_rejected() {
    let mut c = client();
    let mut server = FakeServer::default();

    run(
        &mut c,
        Command::Register {
            display_name: "Ada".to_owned(),
            external_ref: None,
        },
    );

    let req = c.next_push().unwrap().expect("something to push");

    // The first response is lost in transit, so the client sends again.
    let first = server.push(&req);
    let second = server.push(&req);

    assert_eq!(first.accepted.len(), 1);
    assert!(first.duplicates.is_empty());
    assert_eq!(second.duplicates.len(), 1);
    assert!(
        second.rejected.is_empty(),
        "a retry must not look like a failure, or clients would discard \
         work that actually landed"
    );

    let outcome = c.on_push_response(&second).unwrap();
    assert!(!outcome.needs_attention());
    assert!(!c.has_pending().unwrap());
}

#[test]
fn pull_pages_through_a_backlog() {
    let mut a = client();
    let mut b = client();
    let mut server = FakeServer::default();

    let member = run(
        &mut a,
        Command::Register {
            display_name: "Ada".to_owned(),
            external_ref: None,
        },
    )
    .member;
    for i in 1..=25u32 {
        run(
            &mut a,
            Command::Earn {
                member,
                amount: i,
                reason: format!("visit {i}"),
            },
        );
    }
    sync(&mut a, &mut server);

    // Force small pages to exercise the `more` flag.
    let mut pulled = 0;
    loop {
        let mut req = b.next_pull().unwrap();
        req.limit = 4;
        let resp = server.pull(&req);
        let outcome = b.on_pull_response(&resp).unwrap();
        pulled += outcome.applied;
        if !outcome.more {
            break;
        }
    }

    let expected: i64 = (1..=25).sum();
    assert_eq!(pulled, 26, "25 earns plus the registration");
    assert_eq!(b.store().ledger().unwrap().balance(member), expected);
}
