# v0.6.0 idle settings write recovery

The [linked Nano regression](../../sim/tests/nano_endurance.rs) edits the
screen timeout through the wheel with only a formatted internal SD image
attached. It allows 3.125 simulated seconds after committing the edit for the
two-second idle save. The test sends no shutdown or USB requests and moves
only the storage image into each fresh Nano.

| Case | Physical sectors inspected | Timeout shown on fresh boot |
| --- | --- | --- |
| First save interrupted by a data timeout after 64 words of the root directory write | The 30-second record and both FAT allocations were written. The root sector remained empty. | Always On (default) |
| First save during ordinary idle | The root published the hidden `OPENDAC.CFG` file pointing to the 30-second record. | 30 seconds |
| Existing record update interrupted by early transfer completion after 64 words | The full record and root sectors retained their previous bytes. | 30 seconds |
| Same update fault with time for the one-minute idle retry | The 60-second record was written and the root sector retained its previous bytes. | 60 seconds |

Both faults target CMD24 on the byte-addressed internal SD model. The model
commits sectors only after all 512 bytes arrive. The failed first save
leaves an allocated cluster without a directory entry. See the
[FAT32 write ordering](0512-fat.md) for creation and update details. Physical
power interruption, torn sectors and idle persistence on hardware remain
unverified by this regression.

Run from the repository root with an existing linked player ELF.

```sh
export NANO_RX=/Users/joey/Source/EchoLab/target/player/thumbv7m-none-eabi/release/player
cargo test --offline --locked --release -p opendac-sim --test nano_endurance \
  emmc_settings_interrupted_idle_writes -- --ignored --exact --nocapture
```

The verification ELF has SHA-256
`217904d214974e256f6055117710a1463893c1f771b5370da02d6451a3e9bd05`.
