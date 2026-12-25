//! Real Session/Bridge erasure ACK and private files; unrelated host sweeps are substituted.
use super::*;
use crate::app::{bootstrap, recorder, run};
use crate::catalog::session::{self, Session};

#[test]
fn owned_recording_files_are_erased_after_quiescence_and_leftovers_are_acked() {
    let _serial = nj_base::testlock::serial();
    let mt = unsafe { nj_base::task::MainThread::assume() };
    for partial in [false, true] {
        let temp = session::TempSession::new(if partial {
            "recording-erase-partial"
        } else {
            "recording-erase"
        });
        temp.assert_only_target();
        let root = temp.path().parent().unwrap().to_path_buf();
        let outside = root.join("unrelated-recording");
        std::fs::create_dir(&outside).unwrap();
        std::fs::write(outside.join("sentinel"), b"synthetic sentinel").unwrap();
        let recording = root.join("nativejelly-recordings");
        let sink = crate::ui::rec::DirSink::create(&recording.join("latest")).unwrap();
        let initial = bootstrap::Initial::synthetic_home(17, 32517, None).unwrap();
        let mut rec = recorder::Recplay::recording_with_sink(&initial, Box::new(sink)).unwrap();
        rec.tick(0, 0.0); // deliberately still buffered when the confirmed command arrives
        std::os::unix::fs::symlink(&outside, recording.join("external-link")).unwrap();
        std::os::unix::fs::symlink(outside.join("sentinel"), root.join("nativejelly-app-init"))
            .unwrap();
        std::fs::write(root.join("nativejelly-recplay"), outside.to_str().unwrap()).unwrap();
        if partial {
            std::fs::create_dir(root.join("nativejelly-rec")).unwrap();
            std::fs::write(
                root.join("nativejelly-rec/keep"),
                b"unexpected control directory",
            )
            .unwrap();
        } else {
            std::fs::write(root.join("nativejelly-rec"), b"").unwrap();
        }

        let mut bridge = Bridge::for_session_test(crate::auth::SessionInit::captured(Session {
            client_id: "synthetic-erasure".into(),
            ..Default::default()
        }));
        rec.arm_landgate(bridge.landgate());
        bridge.session_adapter =
            super::super::adapters::session::SessionAdapter::live_recording_resources_for_test(
                &mt,
                root.clone(),
            );
        let mut pages = Dispatcher::<AppHost>::new();
        assert!(run::request_local_erasure(
            &mut rec,
            &mut bridge,
            &mut pages
        ));
        assert!(matches!(rec, recorder::Recplay::Off));
        assert!(
            recording.exists(),
            "quiescence precedes the queued Session resource effect"
        );
        assert!(
            temp.path().exists(),
            "enqueue does not perform Session erasure"
        );
        pages.frame_with(
            &mut bridge,
            Tick::default(),
            Vec::new(),
            Vec::new(),
            &mut rec,
            false,
        );
        bridge.settle_session_io_for_test(&mut pages);
        assert_eq!(bridge.auth_read().0.phase, crate::auth::Phase::Deleted);
        assert_eq!(bridge.auth_read().0.delete_leftovers, usize::from(partial));
        assert!(bridge
            .take_reqs()
            .iter()
            .any(|req| matches!(req, LoopReq::LocalDataErased)));
        assert!(!nj_platform::tv::home::restart_requested(), "nothing restarts before the ACK is handled");
        run::finish_local_erasure(&bridge, &mut pages);
        assert!(nj_platform::tv::home::restart_requested() && nj_platform::tv::home::take_exit(),
            "the app starts again once the data is gone, leftovers or not");
        nj_platform::tv::home::restart_if_requested(); // no port here: spends the request
        pages.frame_with(
            &mut bridge,
            Tick::default(),
            Vec::new(),
            Vec::new(),
            &mut rec,
            false,
        );
        assert!(
            matches!(pages.top_arg(), Some(AppArg::Login)),
            "real completion handler returns to login despite leftovers"
        );
        assert!(!temp.path().exists());
        assert!(!recording.exists());
        assert!(std::fs::symlink_metadata(root.join("nativejelly-app-init")).is_err());
        assert!(!root.join("nativejelly-recplay").exists());
        assert_eq!(
            std::fs::read(outside.join("sentinel")).unwrap(),
            b"synthetic sentinel"
        );
        rec.tick(1, 0.016);
        rec.end_frame(&|| 0);
        assert!(!rec.finish(nj_machine::landgate::fixture_gate()));
        assert!(
            !recording.exists(),
            "subsequent frames and shutdown cannot recreate erased data"
        );
        assert_eq!(
            crate::ui::rec::erase_owned_artifacts(&root, crate::app::input::remove_or_prove_absent).len(),
            usize::from(partial),
            "missing files are idempotent; an unremoved control directory remains reported"
        );
        session::ProfilePublisher::new(&mt).publish(None, 0);
        crate::catalog::reset_servers_for_test();
    }
}

/// Everything stored is still here, the answer about an unencrypted server with it, until the server
/// has answered the sign-out; one that never answers does not keep it past its time.
#[test]
fn nothing_is_erased_before_the_server_was_told_or_had_its_time() {
    use std::io::{Read, Write};
    let _serial = nj_base::testlock::serial();
    let mt = unsafe { nj_base::task::MainThread::assume() };
    for answers in [true, false] {
        let temp = session::TempSession::new("erase-after-sign-out");
        session::save(&Session { client_id: "synthetic-erasure".into(), ..Default::default() });
        let file = temp.path().to_path_buf();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = crate::catalog::Origin::parse(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
        let (asked, was_asked) = std::sync::mpsc::channel();
        let (release, released) = std::sync::mpsc::channel::<()>();
        let server = std::thread::spawn(move || {
            let (mut c, _) = listener.accept().unwrap();
            let mut request = [0; 4096];
            let n = c.read(&mut request).unwrap();
            asked.send(String::from_utf8_lossy(&request[..n]).lines().next().unwrap_or("").to_owned()).unwrap();
            released.recv().unwrap();
            let _ = c.write_all(b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        });
        crate::jf::store::set_live(Some(crate::jf::store::Stored::new(&origin, &crate::jf::auth::SignedIn {
            token: "token".into(), user_id: "a".repeat(32), user_name: "person".into(), server_id: "b".repeat(32),
            server_name: "server".into(), server_version: "10.11".into(), device_user: "person".into(), image_tag: String::new(),
        })));
        crate::jf::store::set_plaintext(&"b".repeat(32), "server", &origin, true);
        let mut bridge = Bridge::for_session_test(crate::auth::SessionInit::captured(Session {
            client_id: "synthetic-erasure".into(), ..Default::default() }));
        bridge.session_adapter = super::super::adapters::session::SessionAdapter::live_recording_resources_for_test(
            &mt, file.parent().unwrap().to_path_buf());
        let mut pages = Dispatcher::<AppHost>::new();
        let mut rec = recorder::Recplay::Off;
        assert!(run::request_local_erasure(&mut rec, &mut bridge, &mut pages));
        assert_eq!(was_asked.recv_timeout(std::time::Duration::from_secs(20)).unwrap(), "POST /Sessions/Logout HTTP/1.1");
        for _ in 0..3 {
            run::step_local_erasure(&mut bridge, &mut pages);
            pages.frame_with(&mut bridge, Tick::default(), Vec::new(), Vec::new(), &mut rec, false);
            nj_base::storage_worker::drain_for_test();
        }
        assert!(bridge.session.snapshot_init().pending_erase.is_none(), "the erasure waits for the server");
        assert!(file.exists());
        assert_eq!(crate::jf::store::plaintext_answers().len(), 1);
        assert!(crate::jf::store::current().is_some(), "a write of the kept users meanwhile stores them as they were");
        assert!(crate::catalog::client_opt().is_none(), "no request of the app is sent with the old sign-in");

        if answers {
            release.send(()).unwrap();
            while !crate::app::jf_login::everyone_signed_out() { std::thread::yield_now(); }
        } else {
            crate::app::jf_login::age_sign_outs_for_test();
        }
        run::step_local_erasure(&mut bridge, &mut pages);
        assert!(crate::jf::store::plaintext_answers().is_empty() && crate::jf::store::current().is_none());
        pages.frame_with(&mut bridge, Tick::default(), Vec::new(), Vec::new(), &mut rec, false);
        bridge.settle_session_io_for_test(&mut pages);
        assert_eq!(bridge.auth_read().0.phase, crate::auth::Phase::Deleted);
        assert!(!file.exists());
        if !answers {
            assert!(crate::app::jf_login::exit_wait_for_test().is_zero(), "the exit does not wait a second time");
            release.send(()).unwrap();
        }
        server.join().unwrap();
        while !crate::app::jf_login::sign_outs_ended_for_test() { std::thread::yield_now(); }
        session::ProfilePublisher::new(&mt).publish(None, 0);
        crate::catalog::reset_servers_for_test();
    }
}

/// A credential that survives the clear keeps it retrying: no completion, so no restart.
#[test]
fn a_clear_that_did_not_land_neither_completes_nor_restarts() {
    use std::os::unix::fs::PermissionsExt;
    let _serial = nj_base::testlock::serial();
    let mt = unsafe { nj_base::task::MainThread::assume() };
    let temp = session::TempSession::new("erase-incomplete");
    session::save(&Session { client_id: "synthetic-erasure".into(), account_token: "old".into(), ..Default::default() });
    let file = temp.path().to_path_buf();
    let dir = file.parent().unwrap().to_path_buf();
    let mode = |path: &std::path::Path, mode| std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    let mut bridge = Bridge::for_session_test(crate::auth::SessionInit::captured(Session {
        client_id: "synthetic-erasure".into(), ..Default::default() }));
    bridge.session_adapter =
        super::super::adapters::session::SessionAdapter::live_recording_resources_for_test(&mt, dir.clone());
    let mut pages = Dispatcher::<AppHost>::new();
    let mut rec = recorder::Recplay::Off;
    // Neither unlink (directory) nor neutralize (file) is permitted.
    mode(&file, 0o400);
    mode(&dir, 0o500);
    assert!(run::request_local_erasure(&mut rec, &mut bridge, &mut pages));
    for _ in 0..3 {
        pages.frame_with(&mut bridge, Tick::default(), Vec::new(), Vec::new(), &mut rec, false);
        nj_base::storage_worker::drain_for_test();
    }
    let completed = bridge.take_reqs().iter().any(|req| matches!(req, LoopReq::LocalDataErased));
    mode(&dir, 0o700);
    mode(&file, 0o600);
    assert!(file.exists(), "setup: the credential survived");
    assert!(!completed, "an incomplete clear must not report completion");
    assert!(!nj_platform::tv::home::restart_requested());
    session::ProfilePublisher::new(&mt).publish(None, 0);
    crate::catalog::reset_servers_for_test();
}

#[test]
fn replay_cannot_authorize_erasure_of_a_recording_target() {
    let _serial = nj_base::testlock::serial();
    let mt = unsafe { nj_base::task::MainThread::assume() };
    let temp = session::TempSession::new("replay-no-erasure");
    temp.assert_only_target();
    let before = std::fs::read(temp.path()).unwrap();
    let initial = bootstrap::Initial::synthetic_home(17, 32517, None).unwrap();
    let mut bridge = Bridge::controlled_home(|| 0, &initial, &mt, true);
    let mut pages = Dispatcher::<AppHost>::new();
    let mut rec = recorder::Recplay::Off;
    assert!(!run::request_local_erasure(
        &mut rec,
        &mut bridge,
        &mut pages
    ));
    assert!(std::fs::read(temp.path()).unwrap() == before);
    assert!(bridge.session.snapshot_init().pending_erase.is_none());
}
