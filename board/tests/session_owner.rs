#[path = "../src/bin/player/session.rs"]
mod session;

use session::{Session, SessionMode::*};

#[test]
fn each_mode_requires_the_previous_owner_to_release() {
    let mut session = Session::default();
    assert!(session.acquire(SdRemount));
    assert!(!session.acquire(UsbFile));
    session.mounted();
    assert!(session.owns(Music));
    for next in [LiveTools, UsbDac, UsbFile, Quiescent] {
        assert!(!session.acquire(next));
        session.release(true);
        assert!(session.acquire(next));
        assert!(session.owns(next));
    }
    session.release(true);
    assert!(session.owns(Quiescent));
    assert!(!session.acquire(SdRemount));
}

#[test]
fn an_unverified_release_locks_out_every_future_owner() {
    for mode in [Music, LiveTools, UsbDac, UsbFile, SdRemount] {
        let mut session = Session::default();
        assert!(session.acquire(mode));
        session.release(false);
        assert!(session.blocked());
        session.release(true);
        for next in [Music, LiveTools, UsbDac, UsbFile, SdRemount, Quiescent] {
            assert!(!session.acquire(next));
        }
    }
}
