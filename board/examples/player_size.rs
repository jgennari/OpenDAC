#![cfg_attr(target_os = "none", no_std)]
#![cfg_attr(target_os = "none", no_main)]

#[cfg(not(target_os = "none"))]
fn main() {
    eprintln!("Run scripts/player-size.sh to link the Thumb probe.");
}

#[cfg(target_os = "none")]
mod probe {
    use core::hint::black_box;

    const _: &str = include_str!("player-size.ld");

    #[unsafe(no_mangle)]
    extern "C" fn Reset() -> ! {
        black_box(measure());
        loop {
            core::hint::spin_loop();
        }
    }

    #[panic_handler]
    fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
        loop {
            core::hint::spin_loop();
        }
    }

    #[cfg(not(probe_card))]
    fn measure() -> Option<()> {
        Some(())
    }

    #[cfg(probe_card)]
    use {
        core::task::Poll,
        echolab_board::sd::{Card, Command, Data, Error, Host, Limits, Response},
    };

    // Stop at the host boundary. Opaque return values keep success, failure,
    // pending polls, and arbitrary sector contents visible to the caller.
    #[cfg(probe_card)]
    struct Socket;

    #[cfg(probe_card)]
    impl Host for Socket {
        fn present(&mut self) -> bool {
            black_box(true)
        }

        fn poll_idle(&mut self) -> Result<Poll<()>, Error> {
            black_box(Ok(Poll::Ready(())))
        }

        fn start(&mut self, command: Command) -> Result<(), Error> {
            black_box(command);
            black_box(Ok(()))
        }

        fn poll_response(&mut self) -> Result<Poll<Response>, Error> {
            black_box(Ok(Poll::Ready(Response::NoResponse)))
        }

        fn poll_data(&mut self) -> Result<Poll<Data>, Error> {
            black_box(Ok(Poll::Ready(Data::Word(0))))
        }

        fn abort(&mut self) {
            black_box(());
        }
    }

    #[cfg(probe_library)]
    #[unsafe(no_mangle)]
    static mut PROBE_LIBRARY: echolab_board::library::Library =
        echolab_board::library::Library::EMPTY;

    #[cfg(probe_player)]
    #[unsafe(no_mangle)]
    static mut PROBE_BUFFERS: echolab_board::i2s::Buffers = echolab_board::i2s::Buffers::EMPTY;

    #[cfg(probe_card)]
    fn measure() -> Option<()> {
        let mut socket = Socket;
        let limits = black_box(Limits {
            polls: 4,
            attempts: 2,
        });
        let mut card = Card::init(&mut socket, limits).ok()?;

        #[cfg(not(probe_fat))]
        {
            use echolab_board::fat::BlockDevice;

            let mut sector = [0; 512];
            card.read_sector(black_box(0), &mut sector).ok()?;
            black_box(&sector);
        }

        #[cfg(probe_fat)]
        let mut volume = echolab_board::fat::Fat32::mount(&mut card).ok()?;

        #[cfg(all(probe_fat, not(probe_library)))]
        {
            let mut dir = volume.read_dir(black_box("")).ok()?;
            black_box(dir.next_entry().ok()?);
        }

        #[cfg(probe_library)]
        {
            // SAFETY: Reset calls measure once. The probe has no interrupts
            // or other access to these objects.
            let library = unsafe { &mut *(&raw mut PROBE_LIBRARY) };
            let mut ui = echolab::ui::Ui::default();
            library.open_root(&mut volume, &mut ui).ok()?;
            black_box(library.title(&ui));

            #[cfg(probe_player)]
            {
                ui.input(black_box(echolab::ui::Event::Play));
                if let Some(mut stream) = library.handle(&mut volume, &mut ui).ok()? {
                    // SAFETY: Same single entry and exclusive access as above.
                    let buffers = unsafe { &mut *(&raw mut PROBE_BUFFERS) };
                    let mut tx = echolab_board::i2s::Tx::new(Sink, buffers);
                    tx.start();
                    while tx.try_refill(|pcm| stream.read_frames(&mut ui, pcm)).ok()? {
                        tx.service().ok()?;
                        ui.input(black_box(echolab::ui::Event::Play));
                        if !stream.handle(&mut ui) {
                            break;
                        }
                    }
                    tx.stop();
                    tx.service().ok()?;
                }
            }
        }

        Some(())
    }

    #[cfg(probe_player)]
    struct Sink;

    #[cfg(probe_player)]
    impl echolab_board::i2s::MockDma for Sink {
        type Error = ();

        fn submit(
            &mut self,
            slots: &echolab_board::audio::SlotBuffer,
            words: usize,
        ) -> Result<(), Self::Error> {
            black_box((slots, words));
            black_box(Ok(()))
        }

        fn complete(&mut self) -> Result<bool, Self::Error> {
            black_box(Ok(true))
        }

        fn halt(&mut self) {
            black_box(());
        }
    }
}
