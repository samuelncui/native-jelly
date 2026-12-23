//! Core-owned child module for the approved Session transfer/Pump production traces.
//! Tests use super's real Bridge and dispatcher boundaries, not a replacement Rig.

use super::*;

#[cfg(test)]
mod qr_exhaustion_guard {
    use super::*;
    use crate::auth::owner::{AdmissionId, AdmissionState, Identity, Pending, SessionEvent,
        SessionFx, SessionOp, SessionWorkKey, SESSION_TOTAL_RESERVATIONS};
    use nj_machine::landing::AdmissionError;
    use nj_machine::machine::{RequestId, Stamped};
    use std::sync::mpsc::{sync_channel, SyncSender};
    use std::time::Duration;

    struct Jobs {
        rig: Bridge,
        finish: SyncSender<()>,
        running: Option<std::thread::JoinHandle<()>>,
        delayed: Vec<Box<dyn FnOnce() + Send>>,
    }
    impl Jobs {
        fn defer(&mut self, req: u32, key: SessionWorkKey) -> Result<(), AdmissionError> {
            let delayed = &mut self.delayed;
            self.rig.session_adapter.launch(RequestId(req), key, true,
                |job| { delayed.push(job); true }, |_| {})
        }
    }
    impl Drop for Jobs {
        fn drop(&mut self) {
            self.rig.session_adapter.cancel_all();
            let _ = self.finish.try_send(());
            if let Some(worker) = self.running.take() { let _ = worker.join(); }
            for job in self.delayed.drain(..) {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
            }
        }
    }
    #[derive(Default)]
    struct Cancellation {
        cancelled: Vec<u32>,
        retired: Vec<u32>,
    }
    impl crate::ui::dispatch::Tap<AppHost> for Cancellation {
        fn effect(&mut self, _: u64, effect: &Stamped<AppHost>) {
            match &effect.fx {
                Fx::App(AppFx::SessionEffect(SessionFx::Cancel { requests, .. })) =>
                    self.cancelled.extend(requests.iter().copied()),
                Fx::App(AppFx::SessionEffect(SessionFx::Retire { req })) => self.retired.push(*req),
                _ => {}
            }
        }
    }

    #[test]
    fn qr_allocator_exhaustion_cancel_and_retire_hold_running_producer_until_guard_ack() {
        let key = SessionWorkKey { epoch: u64::from(u32::MAX) + 181, op: SessionOp::Login };
        let mut init = crate::auth::SessionInit::captured(crate::catalog::session::Session {
            client_id: "synthetic-client".into(), ..Default::default()
        });
        init.epoch = key.epoch;
        init.phase = crate::auth::Phase::Creating;
        init.next_qr = u64::MAX;
        init.next_req = SESSION_TOTAL_RESERVATIONS;
        init.pending.insert(1, Pending { key, expected: Identity::of(&init.persisted),
            lifecycle: None, last_arrival: None, capture: None,
            admission: AdmissionState::Awaiting(AdmissionId(1)) });
        let (entered_tx, entered) = sync_channel(1);
        let (finish, finish_rx) = sync_channel(1);
        let mut jobs = Jobs { rig: Bridge::for_session_test(init), finish,
            running: None, delayed: Vec::new() };
        let running = &mut jobs.running;
        let main_thread = std::thread::current().id();
        jobs.rig.session_adapter.launch(RequestId(1), key, true,
            |job| { *running = Some(std::thread::spawn(job)); true }, move |output| {
                assert_ne!(std::thread::current().id(), main_thread);
                output.progress(crate::auth::LoginProgress::CodeReady {
                    epoch: key.epoch, code: "ABCD".into(), qr_png: vec![1, 2, 3],
                }.into()).unwrap();
                entered_tx.send(()).unwrap();
                finish_rx.recv_timeout(Duration::from_secs(10)).expect("main must release producer");
                assert!(output.cancelled());
                // Actual CodeReady producer and running guard, not a network PIN-poll claim.
            }).unwrap();
        entered.recv_timeout(Duration::from_secs(10)).expect("producer must actually enter");
        for req in 2..=SESSION_TOTAL_RESERVATIONS { jobs.defer(req, key).unwrap(); }
        let records = jobs.rig.session_adapter.take_results();
        assert_eq!(records.len(), 1);
        assert!(!records[0].terminal && jobs.rig.session_adapter.admitted(&records[0]));
        let mut d = Dispatcher::<AppHost>::new();
        let mut tap = Cancellation::default();
        let results = records.iter().cloned().map(|r|
            (r.addr, AppMsg::Session(SessionEvent::Result(r)))).collect();
        d.frame_with(&mut jobs.rig, Tick::default(), Vec::new(), results, &mut tap, false);
        assert_eq!(tap.cancelled, [1]);
        assert_eq!(tap.retired, [1]);
        assert_eq!(jobs.rig.auth_read().0.phase, crate::auth::Phase::Error);
        assert_eq!(jobs.rig.auth_read().0.qr_generation, 0);
        assert_eq!(jobs.rig.session.snapshot_init().next_qr, u64::MAX);
        assert!(jobs.rig.session.snapshot_init().pending.is_empty());
        assert!(!jobs.rig.session_adapter.admitted(&records[0]), "processed CodeReady receipt returned");
        assert!(jobs.rig.session_adapter.take_results().is_empty());
        assert!(matches!(jobs.defer(100, key), Err(AdmissionError::Capacity)),
            "logical Cancel+Retire and receipt ACK cannot release this still-running producer");
        jobs.finish.send(()).unwrap();
        jobs.running.take().unwrap().join().unwrap();
        assert!(matches!(jobs.defer(101, key), Err(AdmissionError::Capacity)), "guard terminal still needs main drain");
        assert!(jobs.rig.session_adapter.take_results().is_empty());
        jobs.defer(102, key).expect("completed guard plus main drain releases exactly one reservation");
        assert!(matches!(jobs.defer(103, key), Err(AdmissionError::Capacity)));
    }
}

#[test]
fn admission_refusal_correlation_survives_carried_acceptance_and_transferred_terminal() {
    use crate::auth::owner::{AdmissionId, AdmissionReply, AdmissionState, Identity, Pending,
        SessionEvent, SessionOp, SessionWork, SessionWorkKey, SESSION_TOTAL_RESERVATIONS};
    use nj_machine::machine::{Addr, RequestId};
    fn deliver(rig: &mut Bridge, d: &mut Dispatcher<AppHost>, event: SessionEvent) {
        d.emit(MachineId::Session, Fx::Deliver(MachineId::Session, Delivery::Machine(AppMsg::Session(event))));
        d.frame_with(rig, Tick::default(), Vec::new(), Vec::new(), &mut NoTap, false);
    }
    let key = SessionWorkKey { epoch: u64::from(u32::MAX) + 171, op: SessionOp::Login };
    let fixture = |req| {
        let mut init = crate::auth::SessionInit::captured(crate::catalog::session::Session {
            client_id: "synthetic-client".into(), ..Default::default()
        });
        init.epoch = key.epoch;
        init.phase = crate::auth::Phase::Creating;
        init.next_req = req;
        init.pending.insert(req, Pending { key, expected: Identity::of(&init.persisted),
            lifecycle: None, last_arrival: None, capture: None,
            admission: AdmissionState::Awaiting(AdmissionId(req)) });
        Bridge::for_session_test(init)
    };
    let mut rig = fixture(1);
    let mut delayed = Vec::new();
    rig.session_adapter.launch(RequestId(1), key, true,
        |job| { delayed.push(job); true }, |_| {}).unwrap();
    let negative = AdmissionReply { addr: Addr { to: MachineId::Session, req: RequestId(1) },
        key, correlation: AdmissionId(1), accepted: false };
    assert!(rig.session_adapter.resource_admitted(&negative));
    let before = rig.session_subhash();
    let mut d = Dispatcher::<AppHost>::new();
    deliver(&mut rig, &mut d, SessionEvent::Admission(negative));
    assert_eq!(rig.session_subhash(), before, "resource acceptance protects even before its first observation/reply");
    for _ in 0..crate::ui::dispatch::MAX_STEPS_PRE + crate::ui::dispatch::MAX_STEPS_POST {
        execute_session_command(&mut d, crate::auth::SessionCmd::NoteDeleteLeftovers(0));
    }
    d.emit(MachineId::Session, Fx::Deliver(MachineId::Session, Delivery::Machine(AppMsg::Session(
        SessionEvent::Admission(AdmissionReply { accepted: true, ..negative })))));
    let carried = d.frame_with(&mut rig, Tick::default(), Vec::new(), Vec::new(), &mut NoTap, false);
    assert!(carried.carried > 0);
    assert!(rig.session.snapshot_init().pending[&1].admission == AdmissionState::Awaiting(AdmissionId(1)));
    d.frame_with(&mut rig, Tick::default(), Vec::new(), Vec::new(), &mut NoTap, false);
    assert!(rig.session.snapshot_init().pending[&1].admission == AdmissionState::Accepted(AdmissionId(1)));
    let accepted = rig.session_subhash();
    deliver(&mut rig, &mut d, SessionEvent::Admission(negative));
    assert_eq!(rig.session_subhash(), accepted);
    delayed.pop().unwrap()(); // Real completion guard supplies one terminal; no payload is fabricated.
    let terminal = rig.session_adapter.take_results();
    assert_eq!(terminal.len(), 1);
    assert!(rig.session_adapter.admitted(&terminal[0]));
    assert!(rig.session_adapter.resource_admitted(&negative), "receipt metadata protects after launch metadata is removed");
    deliver(&mut rig, &mut d, SessionEvent::Admission(negative));
    assert_eq!(rig.session_subhash(), accepted);
    deliver(&mut rig, &mut d, SessionEvent::Result(terminal[0].clone()));
    assert!(!rig.session_adapter.admitted(&terminal[0]));
    assert!(rig.session.snapshot_init().pending.is_empty());

    // Independent history: producer already completed/transferred, but neither acceptance nor
    // an observation has reached the owner. Only the adapter's retained receipt can protect it.
    let mut rig = fixture(1);
    let mut d = Dispatcher::<AppHost>::new();
    rig.session_adapter.launch(RequestId(1), key, true, |job| { job(); true }, |_| {}).unwrap();
    let terminal = rig.session_adapter.take_results();
    assert_eq!(terminal.len(), 1);
    assert!(rig.session.snapshot_init().pending[&1].admission == AdmissionState::Awaiting(AdmissionId(1)));
    assert!(rig.session_adapter.resource_admitted(&negative));
    let before = rig.session_subhash();
    deliver(&mut rig, &mut d, SessionEvent::Admission(negative));
    assert_eq!(rig.session_subhash(), before);
    assert!(rig.session_adapter.admitted(&terminal[0]));
    deliver(&mut rig, &mut d, SessionEvent::Result(terminal[0].clone()));
    assert!(rig.session.snapshot_init().pending.is_empty());

    // Contrast with a genuinely capacity-refused request: only its exact negative correlation
    // retires it. All fillers stay in private adapter resources and are cancelled on teardown.
    let req = SESSION_TOTAL_RESERVATIONS + 1;
    let mut rig = fixture(req);
    for id in 1..=SESSION_TOTAL_RESERVATIONS {
        rig.session_adapter.launch(RequestId(id), key, true,
            |job| { delayed.push(job); true }, |_| {}).unwrap();
    }
    let refusal = rig.session_adapter.start_work(RequestId(req), key, AdmissionId(req),
        SessionWork::Login { client_id: "synthetic-client".into() }).unwrap_err();
    assert!(!refusal.accepted && !rig.session_adapter.resource_admitted(&refusal));
    let before = rig.session_subhash();
    deliver(&mut rig, &mut d, SessionEvent::Admission(AdmissionReply {
        correlation: AdmissionId(req + 1), ..refusal
    }));
    assert_eq!(rig.session_subhash(), before, "stale rejection cannot retire never-admitted current work either");
    deliver(&mut rig, &mut d, SessionEvent::Admission(refusal));
    assert!(rig.session.snapshot_init().pending.is_empty());
    assert_eq!(rig.auth_read().0.phase, crate::auth::Phase::Error);
    rig.session_adapter.cancel_all();
    for job in delayed { job(); }
    assert!(rig.session_adapter.take_results().is_empty());
}

#[test]
fn bridge_cached_session_hash_distinguishes_logical_state_without_ui_damage() {
    let init = crate::auth::SessionInit::captured(Default::default());
    let mut other = init.clone();
    other.next_req = 1;
    let mut a = Bridge::for_session_test(init);
    let b = Bridge::for_session_test(other);
    assert_eq!(a.auth_read().0.phase, b.auth_read().0.phase);
    assert_ne!(a.session_subhash(), b.session_subhash());
    assert_eq!(a.session_subhash(), a.session.subhash());
    assert!(a.session.take_logical_dirty());
    let before = a.session_subhash();
    let read = a.session.publication();
    let mut d = Dispatcher::<AppHost>::new();
    execute_session_command(&mut d, crate::auth::SessionCmd::NoteDeleteLeftovers(0));
    d.frame_with(&mut a, Tick::default(), Vec::new(), Vec::new(), &mut NoTap, false);
    assert_eq!(a.session_subhash(), before);
    assert!(!a.session.take_logical_dirty());
    assert!(std::sync::Arc::ptr_eq(&read, &a.session.publication()));
}

#[test]
fn refused_restart_preserves_the_exact_owner_state_through_dispatch() {
    use crate::auth::{Phase, SessionCmd};
    use crate::auth::owner::ReplyTo;
    // Ready, changed phase, and replacement code are the three old wait-identity refusals.
    // Checked allocator exhaustion must also refuse BEFORE cancellation of a matching wait.
    for (phase, generation, epoch, next_req) in [
        (Phase::Ready, 7, 19, 3),
        (Phase::Discovering, 7, 19, 3),
        (Phase::Waiting, 8, 19, 3),
        (Phase::Waiting, 7, u64::MAX, 3),
        (Phase::Waiting, 7, 19, u32::MAX),
    ] {
        let mut init = crate::auth::SessionInit::captured(Default::default());
        init.phase = phase;
        init.qr_gen = generation;
        init.epoch = epoch;
        init.next_req = next_req;
        init.signin_active = true;
        init.apply_pending = true;
        let mut rig = Bridge::for_session_test(init);
        let retained = rig.session.publication();
        let before = rig.session.subhash();
        let mut d = Dispatcher::<AppHost>::new();
        execute_session_command(&mut d, SessionCmd::RestartWait {
            phase: Phase::Waiting, qr_generation: 7,
            reply: ReplyTo { instance: 41, correlation: 9 },
        });
        d.frame_with(&mut rig, Tick::default(), Vec::new(), Vec::new(), &mut NoTap, false);
        assert_eq!(rig.session.subhash(), before, "refusal must leave ALL logical state unchanged");
        assert!(std::sync::Arc::ptr_eq(&retained, &rig.session.publication()));
        let state = rig.session.snapshot_init();
        assert_eq!(state.epoch, epoch);
        assert_eq!(state.next_req, next_req);
        assert!(state.signin_active && state.apply_pending);
        assert!(rig.session_adapter.fixture_resources().registry_writes.is_empty());
        assert!(rig.session_adapter.fixture_resources().coordinator_events.is_empty());
    }
    // This covers owner refusal, not live-screen delivery of the reply; mounted Login tests
    // retain that separate responsibility. The allowed restart branch is mapped separately.
}

#[test]
fn erased_publication_waits_for_carried_resource_completion() {
    use crate::auth::owner::Command;
    let mut init = crate::auth::SessionInit::captured(crate::catalog::session::Session {
        client_id: "synthetic-client".into(), account_token: "synthetic-account".into(),
        ..Default::default()
    });
    init.phase = crate::auth::Phase::Profiles;
    init.pin_code = "old-code".into();
    init.signin_active = true;
    let mut rig = Bridge::for_session_test(init);
    rig.session_adapter.fixture_resources().sweep_leftovers = 2;
    let mut d = Dispatcher::<AppHost>::new();
    for _ in 0..crate::ui::dispatch::MAX_STEPS_PRE + crate::ui::dispatch::MAX_STEPS_POST - 1 {
        execute_session_command(&mut d, Command::NoteDeleteLeftovers(0));
    }
    execute_session_command(&mut d, Command::EraseLocal);
    let first = d.frame_with(&mut rig, Tick::default(), Vec::new(), Vec::new(), &mut NoTap, false);
    assert!(first.carried > 0);
    assert!(!rig.session_adapter.fixture_resources().disk.account_token.is_empty());
    assert_ne!(rig.auth_read().0.phase, crate::auth::Phase::Deleted,
        "logical cancellation is not completion of the still-carried disk/resource erase");
    let erased_epoch = rig.auth_read().0.flow_epoch;
    let pending = rig.session.snapshot_init();
    let restored = crate::auth::SessionMachine::from_init(pending);
    assert_eq!(restored.subhash(), rig.session.subhash(), "pending erase is canonical/init state");
    execute_session_command(&mut d, Command::StartLogin);
    d.frame_with(&mut rig, Tick { ms: 16, dt_us: 16_000 }, Vec::new(), Vec::new(), &mut NoTap, false);
    assert!(rig.session_adapter.fixture_resources().disk.account_token.is_empty());
    assert_eq!(rig.auth_read().0.phase, crate::auth::Phase::Deleted);
    // Preserve the former deleted_ctl constructor assertions through actual queued erasure.
    let erased = rig.session.snapshot_init();
    assert!(erased.persisted.client_id.is_empty());
    assert!(erased.persisted.account_token.is_empty());
    assert!(!erased.signin_active);
    assert!(!erased.apply_pending);
    assert!(erased.pin_code.is_empty());
    assert_eq!(rig.auth_read().0.delete_leftovers, 2);
    assert!(rig.session.snapshot_init().pending_erase.is_none());
    assert!(rig.take_reqs().iter().any(|req| matches!(req, LoopReq::LocalDataErased)));
    let events = &rig.session_adapter.fixture_resources().coordinator_events;
    assert!(matches!(events.first(), Some(crate::auth::owner::CoordinatorAction::CloseTelemetry)));
    assert!(!events.iter().any(|event| matches!(event, crate::auth::owner::CoordinatorAction::SignInStarted)),
        "a carried start cannot launch before erase completion");
    execute_session_command(&mut d, Command::StartLogin);
    d.emit(MachineId::Session, Fx::Deliver(MachineId::Session, Delivery::Machine(AppMsg::Session(
        crate::auth::owner::SessionEvent::Erased { epoch: erased_epoch, leftovers: 99 }))));
    d.frame_with(&mut rig, Tick { ms: 32, dt_us: 16_000 }, Vec::new(), Vec::new(), &mut NoTap, false);
    assert_eq!(rig.auth_read().0.phase, crate::auth::Phase::Creating);
    assert_eq!(rig.auth_read().0.delete_leftovers, 2, "duplicate old completion cannot overwrite a newer flow");
}

#[test]
fn full_transfer_and_refilled_landing_use_production_ingest_and_carried_owner_acks() {
    use crate::auth::owner::{AdmissionId, AdmissionState, Command, Identity, Pending, Receipt,
        SessionEvent, SessionFx, SessionOp, SessionWorkKey,
        SESSION_DATA_RECORDS, SESSION_TOTAL_RESERVATIONS, SESSION_TRANSFER_RECORDS};
    use nj_machine::machine::RequestId;
    // frame_ingest also captures the OTHER stores. Serialize that real frame boundary;
    // Session's own resources remain private and every network operation is injected.
    let _guard = nj_base::testlock::serial();
    let mut init = crate::auth::SessionInit::captured(crate::catalog::session::Session {
        client_id: "synthetic-client".into(), account_token: "synthetic-account".into(),
        ..Default::default()
    });
    let key = SessionWorkKey { epoch: 1, op: SessionOp::ServerRoster };
    init.next_req = 2 * SESSION_TOTAL_RESERVATIONS;
    for req in 1..=init.next_req {
        init.pending.insert(req, Pending { key, expected: Identity::of(&init.persisted),
            lifecycle: None, last_arrival: None, capture: None,
            admission: AdmissionState::Awaiting(AdmissionId(req)) });
    }
    let expected = crate::auth::SessionIdentity::of(&init.persisted);
    let mut rig = Bridge::for_session_test(init);
    let fill = |rig: &mut Bridge, first: u32| {
        for offset in 0..SESSION_TOTAL_RESERVATIONS {
            let expected = expected.clone();
            rig.session_adapter.launch(RequestId(first + offset), key, true,
                |job| { job(); true }, move |output| {
                    if offset == 0 {
                        for _ in 0..SESSION_DATA_RECORDS {
                            assert!(output.progress(crate::auth::AuthProgress::Registry(
                                crate::auth::RegistryProgress::Install { epoch: 1,
                                    expected: Some(expected.clone()), sources: Vec::new(), primary: None })).is_ok());
                        }
                    }
                    // One real completion-guard terminal per reservation.
                }).unwrap();
        }
    };
    fill(&mut rig, 1);
    let mut d = Dispatcher::<AppHost>::new();
    for _ in 0..200 { execute_session_command(&mut d, Command::NoteDeleteLeftovers(0)); }
    let mut first = Vec::new();
    let (_, report) = frame_ingest(&mut d, &mut rig, Tick::default(), Vec::new(), |rig| {
        first = rig.session_adapter.take_results();
        assert_eq!(first.len(), SESSION_TRANSFER_RECORDS);
        first.iter().cloned().map(|record| (record.addr, AppMsg::Session(SessionEvent::Result(record)))).collect()
    }, &mut NoTap);
    assert!(report.carried > 0);
    assert!(rig.session.snapshot_init().pending_commit.is_some());
    assert!(!rig.session.snapshot_init().inbox.is_empty());
    assert!(first.iter().all(|record| rig.session_adapter.admitted(record)));
    fill(&mut rig, SESSION_TOTAL_RESERVATIONS + 1);
    assert!(rig.session_adapter.take_results().is_empty(), "96 transferred credits gate the 96 refilled records");
    // Cancel a transferred resource and duplicate the tail envelope. Its unique logical
    // terminal remains in the owner's FIFO; neither action may return its credit early.
    let tail = first.last().unwrap().clone();
    d.emit(MachineId::Session, Fx::App(AppFx::SessionEffect(SessionFx::Cancel {
        requests: vec![tail.addr.req.0], epoch: 1,
    })));
    d.emit(MachineId::Session, Fx::Deliver(MachineId::Session,
        Delivery::Machine(AppMsg::Session(SessionEvent::Result(tail.clone())))));
    let mut frame = 1;
    while first.iter().any(|record| rig.session_adapter.admitted(record)) {
        assert!(frame < 12, "bounded normal frames must drain the owned FIFO");
        frame_ingest(&mut d, &mut rig, Tick { ms: frame * 16, dt_us: 16_000 }, Vec::new(), |rig| {
            let blocked = rig.session_adapter.take_results();
            assert!(blocked.is_empty(), "no second transfer while any unique old credit remains");
            Vec::new()
        }, &mut NoTap);
        if let Some(acked) = first.iter().find(|record| !rig.session_adapter.admitted(record)) {
            let receipt = Receipt::of(acked);
            let mut mismatch = receipt;
            mismatch.addr.req = RequestId(u32::MAX);
            d.emit(MachineId::Session, Fx::App(AppFx::SessionEffect(SessionFx::Acknowledge(
                vec![receipt, receipt, mismatch]))));
        }
        frame += 1;
    }
    assert!(frame > 2, "the test must retain work across several real frames");
    let mut second = Vec::new();
    frame_ingest(&mut d, &mut rig, Tick { ms: frame * 16, dt_us: 16_000 }, Vec::new(), |rig| {
        second = rig.session_adapter.take_results();
        assert_eq!(second.len(), SESSION_TRANSFER_RECORDS);
        second.iter().cloned().map(|record| (record.addr, AppMsg::Session(SessionEvent::Result(record)))).collect()
    }, &mut NoTap);
    assert!(second[0].arrival > first.last().unwrap().arrival);
    assert!(second.windows(2).all(|pair| pair[0].arrival < pair[1].arrival));
    while second.iter().any(|record| rig.session_adapter.admitted(record)) {
        frame += 1;
        assert!(frame < 24);
        frame_ingest(&mut d, &mut rig, Tick { ms: frame * 16, dt_us: 16_000 }, Vec::new(), |_| Vec::new(), &mut NoTap);
    }
    let state = rig.session.snapshot_init();
    assert!(state.pending.is_empty());
    assert!(state.pending_commit.is_none());
    assert!(state.inbox.is_empty());
    assert!(!state.pump_pending);
    assert!(rig.session_adapter.take_results().is_empty());
}

#[test]
fn endpoint_owner_bridge_preserves_https_pin_and_rejects_native_replacements() {
    use crate::auth::owner::{RegistryPlan, SessionEvent, SessionWork};
    let _guard = nj_base::testlock::serial();
    for replacement in 0..3 {
        crate::catalog::reset_servers_for_test();
        let initial_origin = crate::catalog::Origin::http("127.0.0.1", 9);
        let sid = crate::catalog::register_pinned_with_client_id("synthetic-server", &initial_origin,
            "synthetic-profile-token", None, "synthetic-client", crate::catalog::ConnectionFacts::default());
        let client = crate::catalog::client_for(sid).unwrap();
        let instance = client.instance_gen();
        let token_gen = client.token_gen();
        let grant = crate::catalog::session::SourceRef { machine_id: "synthetic-server".into(),
            name: "Synthetic server".into(), address: "127.0.0.1".into(), port: 9,
            origin_url: initial_origin.base(), token: "synthetic-profile-token".into(),
            owned: true, ..Default::default() };
        let stored = crate::catalog::session::Session {
            client_id: "synthetic-client".into(), account_token: "synthetic-account-token".into(),
            user: crate::catalog::session::UserRef { uuid: "synthetic-profile".into(),
                token: grant.token.clone(), ..Default::default() },
            server: crate::catalog::session::ServerRef { machine_id: grant.machine_id.clone(),
                address: grant.address.clone(), port: grant.port, origin_url: grant.origin_url.clone(),
                token: grant.token.clone(), ..Default::default() },
            sources: vec![grant.clone()], ..Default::default()
        };
        let fresh = crate::catalog::session::SourceRef {
            address: "192.0.2.20".into(), port: 32400,
            origin_url: "https://192-0-2-20.synthetic.plex.direct:32400".into(),
            token: "synthetic-account-grant-not-profile-token".into(),
            tier: Some(crate::catalog::probe::Location::Local), ..grant.clone()
        };
        let expected_origin = fresh.origin().unwrap();
        let expected_pin = fresh.resolve_pin().unwrap();
        assert!(expected_origin.is_tls());
        let mut rig = Bridge::for_session_test(crate::auth::SessionInit::captured(stored));
        rig.session_adapter.fixture_resources().native_endpoints.insert(sid.raw(), client);
        rig.session_adapter.inject_fixture_work(1, move |output, input| {
            let SessionWork::Endpoint { expected, lifecycle, machine_id, .. } = input
                else { panic!("endpoint command launched another operation") };
            assert_eq!(lifecycle.sid, sid.raw());
            assert_eq!(lifecycle.instance_gen, instance);
            assert_eq!(lifecycle.token_gen, token_gen);
            assert_eq!(expected.profile_uuid, "synthetic-profile");
            let probe = crate::auth::settled_probe_for_test(&machine_id,
                crate::catalog::probe::Outcome::Reachable,
                Some(crate::catalog::probe::Location::Local), Some(fresh.address.clone()));
            assert!(output.complete(crate::auth::endpoint_work_fact(1, expected, lifecycle,
                machine_id, Some(fresh), Some(probe))).is_ok());
        });
        let mut d = Dispatcher::<AppHost>::new();
        execute_session_command(&mut d, crate::auth::SessionCmd::RequestEndpoint { sid });
        d.frame_with(&mut rig, Tick::default(), Vec::new(), Vec::new(), &mut NoTap, false);
        let records = rig.session_adapter.take_results();
        assert_eq!(records.len(), 1);
        assert!(rig.session_adapter.fixture_resources().registry_writes.is_empty());
        assert_eq!(rig.session_adapter.fixture_resources().disk.sources[0].origin_url, initial_origin.base());
        rig.session_adapter.fixture_resources().disk.playback_quality = Some(crate::catalog::session::PlaybackQuality::Original);
        match replacement {
            1 => {
                client.set_token("synthetic-new-profile-token");
                assert!(std::ptr::eq(client, crate::catalog::client_for(sid).unwrap()));
                assert_ne!(client.token_gen(), token_gen);
                assert_eq!(client.instance_gen(), instance);
            }
            2 => {
                let newer = crate::catalog::Origin::http("127.0.0.1", 10);
                let replaced_sid = crate::catalog::register_pinned_with_client_id("synthetic-server", &newer,
                    "synthetic-new-profile-token", None, "synthetic-client", crate::catalog::ConnectionFacts::default());
                assert_eq!(replaced_sid, sid);
                assert!(!std::ptr::eq(client, crate::catalog::client_for(sid).unwrap()));
                assert_ne!(crate::catalog::client_for(sid).unwrap().instance_gen(), instance);
            }
            _ => {}
        }
        let results = records.iter().cloned().map(|envelope| (envelope.addr,
            AppMsg::Session(SessionEvent::Result(envelope)))).collect();
        d.frame_with(&mut rig, Tick { ms: 16, dt_us: 16_000 }, Vec::new(), results, &mut NoTap, false);
        let resources = rig.session_adapter.fixture_resources();
        assert_eq!(resources.disk.playback_quality, Some(crate::catalog::session::PlaybackQuality::Original));
        if replacement == 0 {
            let [RegistryPlan::Endpoint { source, .. }] = resources.registry_writes.as_slice()
                else { panic!("positive endpoint observation did not commit exactly one route") };
            assert_eq!(source.origin().unwrap(), expected_origin);
            assert_eq!(source.resolve_pin().as_ref(), Some(&expected_pin));
            assert_eq!(source.token, "synthetic-profile-token");
            assert_eq!(resources.disk.sources[0].origin_url, expected_origin.base());
            let installed = crate::catalog::client_for(sid).unwrap();
            assert_eq!(installed.origin(), &expected_origin);
            assert_eq!(installed.resolve_pin(), Some(&expected_pin));
        } else {
            assert!(resources.registry_writes.is_empty());
            assert_eq!(resources.disk.sources[0].origin_url, initial_origin.base());
            assert_ne!(crate::catalog::client_for(sid).unwrap().origin(), &expected_origin);
        }
        assert!(rig.session.snapshot_init().pending.is_empty());
        assert!(rig.session.snapshot_init().pending_commit.is_none());
        assert!(records.iter().all(|record| !rig.session_adapter.admitted(record)));
    }
    crate::catalog::reset_servers_for_test();
}
