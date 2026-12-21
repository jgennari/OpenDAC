# Stock and EchoLab battery runtime

This is a protocol for a future matched comparison of usable battery runtime. The [stock 1.6.0 analysis](../firmware/power.md#installed-160-trace) describes display standby, conditional interrupt wait, and low-battery handling. The [USB-powered menu test](menu.md) and [audio hardware evidence](../hardware/audio-hardware.md) leave equivalent battery playback unverified. Begin a recorded playback campaign only after both builds can safely sustain the chosen workload with their normal low-battery protections. This repository has no measured runtime result from this protocol.

## Plan a campaign

1. Record the exact stock and EchoLab image hashes and use one physical unit, battery, and SD card throughout. Assign a workload ID to a written workload recipe. For continuous playback, log the exact file or playlist hashes, encoding, repeat mode, and any elapsed-time interaction schedule. Match the headphone or test load, measured output level using the same reference, and display brightness and timeout behavior. Verify equivalent service before beginning. Use another campaign for a different workload.
2. Assign a conditions ID to a dated run sheet. Fix the charging method, normal full-charge indication, unplugged rest interval, battery-only ambient temperature band, timer, and endpoint criteria. Record charge completion and actual rest and temperature for each run. Repeat the same charge, rest, and settings verification before every trial. Disconnect USB and any external power for the entire timed run.
3. Predeclare an even number of pairs and a per-trial timeout in whole seconds. Block the schedule in groups of two pairs, one stock-first and one EchoLab-first per block. Record the order before running the block. Run each pair consecutively under the same conditions, with the full preparation repeated between trials.
4. Start the monotonic timer at the first verified delivery of the chosen service. For continuous playback, use the first audible output and log the first sustained loss of playback associated with normal low-battery shutdown. Use the same passive observation method and confirmation interval for both arms, and timestamp the first loss. Round elapsed time to whole seconds. Record start and end times, endpoint evidence, and any deviations on the run sheet. A crash, reset, missed endpoint, timeout, supply interruption, or condition mismatch invalidates the affected pair. Keep the failed attempts in the run sheet. Use a predeclared replacement policy for entire failed pairs, preserving order and reporting replacements with the results.

## Compare the CSV offline

Supply one row per trial, with pair IDs numbered consecutively from 1 and positions 1 and 2 in run order. Use `recorded` for operator-recorded trials and `mock` for synthetic examples. The example below is entirely mock data.

```csv
source,pair,position,firmware,build_id,device_id,battery_id,workload_id,conditions_id,supply,status,seconds
mock,1,1,stock,stock-example,nano-example,cell-example,loop-example,setup-example,battery,complete,36000
mock,1,2,echolab,echo-example,nano-example,cell-example,loop-example,setup-example,battery,complete,36120
mock,2,1,echolab,echo-example,nano-example,cell-example,loop-example,setup-example,battery,complete,35880
mock,2,2,stock,stock-example,nano-example,cell-example,loop-example,setup-example,battery,complete,35940
```

```sh
cargo run --offline --locked --quiet -p echolab-xtask -- bench-power bench.csv --pairs 2 --timeout-s 54000
cargo test --offline --locked -p echolab-xtask power_bench
```

Use `complete` only for trials that met the declared endpoint and all run-sheet criteria. The tool requires the predeclared number of complete battery-only pairs, identical campaign IDs, distinct fixed builds, and opposite run orders within each block. Matching IDs depend on the operator's run sheet. The tool cannot verify physical conditions or detect omitted failed attempts.

Each pair yields EchoLab minus stock in seconds. Report the individual differences, median, and range with the build hashes, run conditions, and failed attempts. These describe repeat runs for one battery, device, workload, and endpoint. Runtime also depends on shutdown behavior. The comparison gives neither power draw nor a population estimate, and the mock numbers carry no experimental meaning.
