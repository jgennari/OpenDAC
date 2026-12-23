# Physical SD sector writes

`OwnedCard<Controller<R>>::write_sector(lba, &sector)` performs one synchronous CMD24 write to a high-capacity SD card. `R` implements the ordered 32-bit `Registers` interface; the physical player uses its SDMMC0 bus. Call it only while the caller owns the controller and no native streaming read is active.

The method rejects sectors outside the CSD capacity and cards with the CSD permanent or temporary write-protect bit. It sends 512 bytes through the transmit FIFO, checks controller command and data faults (including CRC), waits for transfer completion and DAT0 idle, then issues CMD13 and requires transfer state with ready-for-data. Register time bounds and poll budgets limit each wait. A removal edge or transfer failure invalidates the card handle and powers off the controller; remount before further access. A range or CSD protection error leaves the handle usable.

Build and test from the repository root with `cargo test -p opendac-board sd::controller::tests --lib`. The fake register tests cover FIFO contents, bounds of transfer completion, write CRC faults, timeout, removal, CSD protection and final card status. This is a physical sector API only; it does not modify a filesystem or provide power-loss atomicity. No hardware write, analog output, or media endurance test has been performed.
