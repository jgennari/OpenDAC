//! Cooperative SD reads for an unpublished USB bank.

use super::{Command, Controller, Data, Error, Host, OwnedCard, Phase, Registers};
use core::task::Poll;

const FIFO_WORDS_PER_POLL: usize = 16;

struct BatchRead {
    len: u8,
    filled: u16,
    step: Step,
    polls: u32,
}

#[derive(Clone, Copy)]
enum Step {
    Start(Command),
    Response(Command),
    Data,
    Done,
}

impl Step {
    fn timeout(self) -> Error {
        Error::Timeout(match self {
            Self::Start(Command::StopTransmission) | Self::Response(_) => Phase::Response,
            Self::Start(_) => Phase::Idle,
            Self::Data => Phase::Data,
            Self::Done => unreachable!(),
        })
    }
}

/// Owns an SD card and cooperative read state for a File-mode storage adapter.
pub struct BatchReader<R> {
    pub(super) card: OwnedCard<Controller<R>>,
    batch: Option<BatchRead>,
}

impl<R: Registers> BatchReader<R> {
    pub fn new(card: OwnedCard<Controller<R>>) -> Self {
        Self { card, batch: None }
    }

    /// Access the card for synchronous I/O and media checks between batches.
    pub fn card_mut(&mut self) -> Result<&mut OwnedCard<Controller<R>>, Error> {
        if self.batch.is_some() {
            return Err(Error::BatchInProgress);
        }
        Ok(&mut self.card)
    }

    /// Recover the controller, retiring an unfinished batch first. Retirement
    /// evidence remains on the returned controller.
    pub fn into_host(mut self) -> Controller<R> {
        if self.batch.is_some() {
            self.card.invalidate();
        }
        self.card.into_host()
    }

    /// Reserve the controller for a read of 1 through 32 sectors. No command
    /// is issued until polled. Access through card_mut is blocked until completion.
    pub fn begin_read_batch(&mut self, lba: u64, sectors: usize) -> Result<(), Error> {
        let lba = self.card_mut()?.batch_address(lba, sectors)?;
        let len = sectors as u8;
        let command = if len == 1 {
            Command::Read(lba)
        } else {
            Command::ReadMultiple(lba, len)
        };
        self.card.host.require_checked_retirement();
        self.batch = Some(BatchRead {
            len,
            filled: 0,
            step: Step::Start(command),
            polls: self.card.polls,
        });
        Ok(())
    }

    /// Advance one command step or drain at most 16 FIFO words. Supply the
    /// same unpublished bank on every call. Publish it only on Ready(()).
    /// A wrong-length bank, removal or transfer fault retires the session.
    /// The returned error describes the transfer. Retirement evidence stays
    /// on the controller and can be checked after into_host().
    pub fn poll_read_batch(&mut self, data: &mut [[u8; 512]]) -> Result<Poll<()>, Error> {
        let mut batch = self.batch.take().ok_or(Error::Invalidated)?;
        let result = self.advance_batch(&mut batch, data);
        match result {
            Ok(Poll::Pending) => self.batch = Some(batch),
            Ok(Poll::Ready(())) => (),
            Err(_) => self.card.invalidate(),
        }
        result
    }

    /// Abandon an active batch, invalidate the card and verify retirement
    /// without issuing SD commands. Call before releasing the bank on USB
    /// reset. With no active batch this preserves a healthy card.
    pub fn cancel_read_batch(&mut self) -> Result<(), Error> {
        if self.batch.take().is_some() {
            self.card.sectors = 0;
        }
        if self.card.sectors == 0 {
            self.card.host.power_off_checked()
        } else {
            Ok(())
        }
    }

    fn advance_batch(
        &mut self,
        batch: &mut BatchRead,
        data: &mut [[u8; 512]],
    ) -> Result<Poll<()>, Error> {
        if data.len() != usize::from(batch.len) {
            return Err(Error::BadLength);
        }
        self.card.ensure_present()?;
        if batch.polls == 0 {
            return Err(batch.step.timeout());
        }
        let result = self.batch_step(batch, data.as_flattened_mut());
        self.card.ensure_present()?;
        if result?.is_ready() {
            batch.polls = self.card.polls;
            if matches!(batch.step, Step::Done) {
                return Ok(Poll::Ready(()));
            }
        } else {
            batch.polls -= 1;
            if batch.polls == 0 {
                return Err(batch.step.timeout());
            }
        }
        Ok(Poll::Pending)
    }

    fn batch_step(&mut self, batch: &mut BatchRead, data: &mut [u8]) -> Result<Poll<()>, Error> {
        match batch.step {
            Step::Start(cmd) => {
                // CMD18 leaves the data FSM busy. CMD12 is the explicit
                // stop/abort command and bypasses the normal idle wait.
                if cmd != Command::StopTransmission && self.card.host.poll_idle()?.is_pending() {
                    return Ok(Poll::Pending);
                }
                self.card.host.start(cmd)?;
                batch.step = Step::Response(cmd);
            }
            Step::Response(cmd) => {
                let Poll::Ready(response) = self.card.host.poll_response()? else {
                    return Ok(Poll::Pending);
                };
                let status = OwnedCard::<Controller<R>>::checked_r1(response, cmd)?;
                batch.step = match cmd {
                    Command::StopTransmission => Step::Start(Command::Status(self.card.rca)),
                    Command::Status(_) => {
                        OwnedCard::<Controller<R>>::check_transfer_status(status)?;
                        Step::Done
                    }
                    _ => Step::Data,
                };
            }
            Step::Data => {
                let before = batch.filled;
                for _ in 0..FIFO_WORDS_PER_POLL {
                    match self.card.host.poll_data()? {
                        Poll::Pending => break,
                        Poll::Ready(Data::Word(word)) => {
                            let tail = &mut data[usize::from(batch.filled)..];
                            let bytes = tail.first_chunk_mut::<4>().ok_or(Error::BadLength)?;
                            *bytes = word.to_le_bytes();
                            batch.filled += 4;
                        }
                        Poll::Ready(Data::Complete) => {
                            if usize::from(batch.filled) != data.len() {
                                return Err(Error::BadLength);
                            }
                            batch.step = if batch.len == 1 {
                                Step::Done
                            } else {
                                Step::Start(Command::StopTransmission)
                            };
                            return Ok(Poll::Ready(()));
                        }
                    }
                }
                if before == batch.filled {
                    return Ok(Poll::Pending);
                }
            }
            Step::Done => unreachable!(),
        }
        Ok(Poll::Ready(()))
    }
}
