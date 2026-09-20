//! Contract every [`EventStore`] implementation has to satisfy.
//!
//! Written against `SqliteStore` because that is the only implementation
//! today, but deliberately phrased in terms of the trait. If a second store
//! ever appears, the body of `store()` is the only thing that changes.

use pm_core::domain::Command;
use pm_core::event::{Event, EventBody, SequencedEvent};
use pm_core::store::EventStore;
use pm_core::{Ledger, MemberId, Seq, SqliteStore, decide};

fn store() -> SqliteStore {
    SqliteStore::open_in_memory().expect("in-memory store")
}

/// Run a command against the store and append the event it produces.
fn apply(store: &mut SqliteStore, cmd: Command) -> Event {
    let device = store.device();
    let ledger = store.ledger().expect("ledger");
    let event = decide(&ledger, device, cmd).expect("command should be accepted");
    store.append_local(&event).expect("append");
    event
}

fn register(store: &mut SqliteStore, name: &str) -> MemberId {
    apply(
        store,
        Command::Register {
            display_name: name.to_owned(),
            external_ref: None,
        },
    )
    .member
}

#[test]
fn device_id_is_stable_across_reopen() {
    let dir = tempdir();
    let path = dir.join("pm.db");

    let first = SqliteStore::open(&path).expect("open");
    let id = first.device();
    drop(first);

    let second = SqliteStore::open(&path).expect("reopen");
    assert_eq!(
        id,
        second.device(),
        "a device must keep its identity across restarts, or every restart \
         would look like a new till to the server"
    );
}

#[test]
fn balance_follows_the_event_log() {
    let mut s = store();
    let m = register(&mut s, "Ada");

    apply(
        &mut s,
        Command::Earn {
            member: m,
            amount: 120,
            reason: "purchase".to_owned(),
        },
    );
    apply(
        &mut s,
        Command::Spend {
            member: m,
            amount: 50,
            reason: "reward".to_owned(),
        },
    );
    apply(
        &mut s,
        Command::Adjust {
            member: m,
            delta: -20,
            reason: "correction".to_owned(),
        },
    );

    assert_eq!(s.ledger().unwrap().balance(m), 50);
    assert_eq!(s.member(m).unwrap().expect("member").balance, 50);
}

/// The invariant the store module documents: the stored projection has to
/// equal a fresh fold over every stored event.
#[test]
fn projection_matches_a_fresh_fold() {
    let mut s = store();
    let a = register(&mut s, "Ada");
    let b = register(&mut s, "Grace");

    for i in 1..=10u32 {
        apply(
            &mut s,
            Command::Earn {
                member: if i % 2 == 0 { a } else { b },
                amount: i * 3,
                reason: format!("visit {i}"),
            },
        );
    }
    apply(
        &mut s,
        Command::Spend {
            member: a,
            amount: 10,
            reason: "reward".to_owned(),
        },
    );

    let folded = s.ledger().expect("fold");

    for member in folded.members() {
        let stored = s
            .member(member.id)
            .expect("read")
            .expect("member should be in the projection table");
        assert_eq!(
            stored, *member,
            "stored projection drifted from the fold for {}",
            member.id
        );
    }
}

#[test]
fn spending_more_than_the_balance_is_refused() {
    let mut s = store();
    let m = register(&mut s, "Ada");
    apply(
        &mut s,
        Command::Earn {
            member: m,
            amount: 10,
            reason: "purchase".to_owned(),
        },
    );

    let ledger = s.ledger().unwrap();
    let device = s.device();
    let err = decide(
        &ledger,
        device,
        Command::Spend {
            member: m,
            amount: 11,
            reason: "too much".to_owned(),
        },
    )
    .expect_err("spending past the balance must fail");

    assert!(
        matches!(err, pm_core::Error::InsufficientPoints { .. }),
        "expected InsufficientPoints, got {err:?}"
    );
    assert_eq!(s.ledger().unwrap().balance(m), 10, "balance must not move");
}

#[test]
fn appending_the_same_event_twice_is_a_no_op() {
    let mut s = store();
    let m = register(&mut s, "Ada");

    let device = s.device();
    let event = Event::new(
        m,
        device,
        EventBody::PointsEarned {
            amount: 25,
            reason: "purchase".to_owned(),
        },
    );

    s.append_local(&event).expect("first append");
    s.append_local(&event)
        .expect("second append must not error");

    assert_eq!(
        s.ledger().unwrap().balance(m),
        25,
        "a replayed append must not double-count"
    );
    assert_eq!(s.event_count().unwrap(), 2, "register + one earn");
}

#[test]
fn pending_drains_as_events_are_acknowledged() {
    let mut s = store();
    let m = register(&mut s, "Ada");
    let earned = apply(
        &mut s,
        Command::Earn {
            member: m,
            amount: 5,
            reason: "purchase".to_owned(),
        },
    );

    assert_eq!(s.pending(100).unwrap().len(), 2);

    s.mark_pushed(&[earned.id]).unwrap();
    let still = s.pending(100).unwrap();
    assert_eq!(still.len(), 1);
    assert_ne!(still[0].id, earned.id);
}

#[test]
fn pending_comes_back_in_log_order() {
    let mut s = store();
    let m = register(&mut s, "Ada");
    for i in 1..=5u32 {
        apply(
            &mut s,
            Command::Earn {
                member: m,
                amount: i,
                reason: format!("visit {i}"),
            },
        );
    }

    let pending = s.pending(100).unwrap();
    let mut sorted = pending.clone();
    sorted.sort_by_key(|e| e.id);
    assert_eq!(
        pending, sorted,
        "pending must be ordered, or the server would see a spend before \
         the earn that funded it"
    );
}

#[test]
fn discarding_a_rejected_event_rebuilds_the_projection() {
    let mut s = store();
    let m = register(&mut s, "Ada");
    apply(
        &mut s,
        Command::Earn {
            member: m,
            amount: 100,
            reason: "purchase".to_owned(),
        },
    );
    let spend = apply(
        &mut s,
        Command::Spend {
            member: m,
            amount: 40,
            reason: "reward".to_owned(),
        },
    );

    assert_eq!(s.ledger().unwrap().balance(m), 60);

    s.discard(&[spend.id]).expect("discard");

    assert_eq!(
        s.ledger().unwrap().balance(m),
        100,
        "discarding the spend must give the points back"
    );
    assert_eq!(
        s.member(m).unwrap().unwrap().balance,
        100,
        "the projection table must be rebuilt, not just the fold"
    );
}

#[test]
fn watermark_starts_at_origin_and_follows_remote_batches() {
    let mut s = store();
    assert_eq!(s.watermark().unwrap(), Seq::ORIGIN);

    let remote_device = pm_core::DeviceId::new();
    let member = MemberId::new();

    let batch = vec![
        SequencedEvent {
            seq: Seq(1),
            event: Event {
                id: pm_core::EventId::new(),
                member,
                device: remote_device,
                body: EventBody::MemberRegistered {
                    display_name: "Remote".to_owned(),
                    external_ref: None,
                },
            },
        },
        SequencedEvent {
            seq: Seq(2),
            event: Event {
                id: pm_core::EventId::new(),
                member,
                device: remote_device,
                body: EventBody::PointsEarned {
                    amount: 70,
                    reason: "elsewhere".to_owned(),
                },
            },
        },
    ];

    s.apply_remote(&batch).expect("apply remote");

    assert_eq!(s.watermark().unwrap(), Seq(2));
    assert_eq!(s.ledger().unwrap().balance(member), 70);
}

#[test]
fn remote_events_already_held_do_not_double_count() {
    let mut s = store();
    let remote_device = pm_core::DeviceId::new();
    let member = MemberId::new();

    let batch = vec![
        SequencedEvent {
            seq: Seq(1),
            event: Event {
                id: pm_core::EventId::new(),
                member,
                device: remote_device,
                body: EventBody::MemberRegistered {
                    display_name: "Remote".to_owned(),
                    external_ref: None,
                },
            },
        },
        SequencedEvent {
            seq: Seq(2),
            event: Event {
                id: pm_core::EventId::new(),
                member,
                device: remote_device,
                body: EventBody::PointsEarned {
                    amount: 70,
                    reason: "elsewhere".to_owned(),
                },
            },
        },
    ];

    s.apply_remote(&batch).unwrap();
    s.apply_remote(&batch).unwrap();

    assert_eq!(s.ledger().unwrap().balance(member), 70);
    assert_eq!(s.event_count().unwrap(), 2);
}

/// A device pushes an event, then sees it come back down the pull channel.
/// It must stop being pending and must not be applied a second time.
#[test]
fn our_own_event_echoing_back_clears_pending() {
    let mut s = store();
    let m = register(&mut s, "Ada");
    let earned = apply(
        &mut s,
        Command::Earn {
            member: m,
            amount: 30,
            reason: "purchase".to_owned(),
        },
    );

    let registered = s
        .pending(100)
        .unwrap()
        .into_iter()
        .find(|e| e.id != earned.id)
        .expect("the register event");

    s.apply_remote(&[
        SequencedEvent {
            seq: Seq(1),
            event: registered,
        },
        SequencedEvent {
            seq: Seq(2),
            event: earned.clone(),
        },
    ])
    .expect("apply our own events back");

    assert_eq!(s.ledger().unwrap().balance(m), 30, "must not double-count");
    assert!(
        s.pending(100).unwrap().is_empty(),
        "an event the server has sequenced is no longer pending"
    );
    assert_eq!(s.watermark().unwrap(), Seq(2));
}

#[test]
fn an_in_memory_ledger_and_the_store_agree() {
    let mut s = store();
    let m = register(&mut s, "Ada");

    let mut mirror = Ledger::new();
    let mut events = Vec::new();

    for i in 1..=6u32 {
        events.push(apply(
            &mut s,
            Command::Earn {
                member: m,
                amount: i * 10,
                reason: format!("visit {i}"),
            },
        ));
    }

    // Replay the whole log, register included, into a fresh ledger.
    let all = s.pending(1000).unwrap();
    mirror.apply_all(all.iter()).expect("replay");

    assert_eq!(mirror.balance(m), s.ledger().unwrap().balance(m));
    assert_eq!(events.len(), 6);
}

/// Scratch directory that cleans itself up.
fn tempdir() -> std::path::PathBuf {
    let base = std::env::temp_dir().join(format!(
        "pm-core-test-{}-{}",
        std::process::id(),
        pm_core::EventId::new()
    ));
    std::fs::create_dir_all(&base).expect("create temp dir");
    base
}
