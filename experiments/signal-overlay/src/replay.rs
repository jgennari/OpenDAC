use crate::{abi::*, oracle::Oracle};
use opendac_thumb::{Bus, Cpu};
use std::path::Path;

const SERVICE: u32 = 0x0800_0000;
const RETURN: u32 = SERVICE + 8;
const STATE: u32 = 0x2000_0000;
const REQUEST: u32 = STATE + CAPACITY;
const PCM: u32 = REQUEST + 0x20;
const COUNTER: u32 = PCM + 3840;
const STACK: u32 = 0x2000_8000;
const STACK_TOP: u32 = STACK + 4096;
const MAX_STEPS: u32 = 200_000;
const SENTINEL: u32 = 0xa5a5_a5a5;

// Thumb: ldr r1, [r0]; adds r1, #1; str r1, [r0]; bx lr.
const COUNTER_SERVICE: [u8; 8] = [0x01, 0x68, 0x01, 0x31, 0x01, 0x60, 0x70, 0x47];

struct Machine {
    code: Vec<u8>,
    descriptor: Image,
    state: Vec<u8>,
    request: [u8; 16],
    pcm: [u8; 3840],
    counter: [u8; 4],
    stack: [u8; 4096],
    stack_low: u32,
    pcm_written: u32,
}

fn region(address: u32, size: u32, base: u32, len: usize) -> Option<std::ops::Range<usize>> {
    let start = address.checked_sub(base)? as usize;
    let end = start.checked_add(size as usize)?;
    (end <= len).then_some(start..end)
}

impl Bus for Machine {
    fn fetch16(&mut self, address: u32) -> Result<u16, String> {
        for (base, bytes) in [
            (BASE + HEADER_BYTES, &self.code[HEADER_BYTES as usize..]),
            (SERVICE, COUNTER_SERVICE.as_slice()),
        ] {
            if let Some(range) = region(address, 2, base, bytes.len()) {
                return Ok(u16::from_le_bytes(bytes[range].try_into().unwrap()));
            }
        }
        Err(format!("unmapped instruction fetch at {address:#010x}"))
    }

    fn read(&mut self, address: u32, size: u32) -> Result<u32, String> {
        for (base, bytes) in [
            (BASE, self.code.as_slice()),
            (STATE, &self.state),
            (REQUEST, &self.request),
            (PCM, &self.pcm),
            (COUNTER, &self.counter),
            (STACK, &self.stack),
        ] {
            if let Some(range) = region(address, size, base, bytes.len()) {
                let mut word = [0; 4];
                word[..size as usize].copy_from_slice(&bytes[range]);
                return Ok(u32::from_le_bytes(word));
            }
        }
        Err(format!("unmapped read at {address:#010x} ({size} bytes)"))
    }

    fn write(&mut self, address: u32, size: u32, value: u32) -> Result<(), String> {
        for (base, bytes) in [
            (STATE, self.state.as_mut_slice()),
            (PCM, &mut self.pcm),
            (COUNTER, &mut self.counter),
            (STACK, &mut self.stack),
        ] {
            if let Some(range) = region(address, size, base, bytes.len()) {
                bytes[range].copy_from_slice(&value.to_le_bytes()[..size as usize]);
                if base == STACK {
                    self.stack_low = self.stack_low.min(address);
                }
                if base == PCM {
                    self.pcm_written = self.pcm_written.max(address + size - PCM);
                }
                return Ok(());
            }
        }
        Err(format!(
            "unmapped or read-only write at {address:#010x} ({size} bytes)"
        ))
    }
}

#[derive(Default, Debug)]
struct Costs {
    steps: u32,
    cycles: u32,
    stack: u32,
    service_gap: u32,
}

impl Costs {
    fn record(&mut self, call: &Self) {
        self.steps = self.steps.max(call.steps);
        self.cycles = self.cycles.max(call.cycles);
        self.stack = self.stack.max(call.stack);
        self.service_gap = self.service_gap.max(call.service_gap);
    }
}

impl Machine {
    fn load(&mut self, kind: u32, code: &[u8]) {
        self.descriptor = Image::parse(kind, code).expect("admit module descriptor");
        // Replace the entire previous execution view. There is no executable
        // stale suffix after a smaller module takes the window.
        self.code.clear();
        self.code.extend_from_slice(code);
        assert_eq!(self.code, code);
    }

    fn new() -> Self {
        Self {
            code: Vec::new(),
            descriptor: Image {
                init: 0,
                render: 0,
                state_bytes: 0,
                state_align: 0,
            },
            state: Vec::new(),
            request: [0; 16],
            pcm: [0; 3840],
            counter: [0; 4],
            stack: [0; 4096],
            stack_low: STACK_TOP,
            pcm_written: 0,
        }
    }

    fn call(&mut self, entry: u32, args: [u32; 4]) -> Result<(u32, Costs), String> {
        let mut cpu = Cpu::new(STACK_TOP, BASE + entry);
        for (register, value) in args.into_iter().enumerate() {
            cpu.write_register(register, value);
        }
        for register in 4..=11 {
            cpu.write_register(register, SENTINEL ^ register as u32);
        }
        cpu.write_register(14, RETURN | 1);
        self.stack_low = STACK_TOP;
        let mut costs = Costs::default();
        let mut previous_service = 0;
        while cpu.pc() != RETURN {
            let pc = cpu.pc();
            assert!(costs.steps < MAX_STEPS, "step limit at {pc:#010x}");
            if pc == SERVICE {
                let index = u32::from_le_bytes(self.counter) + 1;
                assert_eq!(cpu.register(0), COUNTER);
                assert_eq!(self.pcm_written, index * 32 * 8, "callback frame");
                costs.service_gap = costs.service_gap.max(costs.cycles - previous_service);
                previous_service = costs.cycles;
            }
            cpu.step(self)
                .map_err(|err| format!("PC {pc:#010x}: {err}"))?;
            costs.steps += 1;
            costs.cycles += cpu.cycles();
            self.stack_low = self.stack_low.min(cpu.register(13));
        }
        assert_eq!(cpu.register(13), STACK_TOP);
        for register in 4..=11 {
            assert_eq!(cpu.register(register), SENTINEL ^ register as u32);
        }
        costs.stack = STACK_TOP - self.stack_low;
        if previous_service != 0 {
            costs.service_gap = costs.service_gap.max(costs.cycles - previous_service);
        }
        Ok((cpu.register(0), costs))
    }

    fn init(&mut self, id: u32, hz: u32) -> Costs {
        self.state = vec![0; self.descriptor.state_bytes as usize];
        let (result, costs) = self
            .call(
                self.descriptor.init,
                [STATE, self.descriptor.state_bytes, id, hz],
            )
            .unwrap();
        assert_eq!(result, 0);
        costs
    }

    fn prepare(&mut self, request: Request) {
        for (slot, value) in self.request.chunks_exact_mut(4).zip([
            request.id,
            request.hz,
            request.flags,
            request.service_context,
        ]) {
            slot.copy_from_slice(&value.to_le_bytes());
        }
        self.pcm.fill(0xa5);
        self.counter.fill(0);
        self.pcm_written = 0;
    }

    fn compare(
        &mut self,
        oracle: &mut Oracle,
        id: u32,
        hz: u32,
        flags: u32,
        service: bool,
    ) -> (u32, Costs) {
        let request = Request {
            id,
            hz,
            flags,
            service_context: COUNTER,
        };
        self.prepare(request);
        let mut expected = [[SENTINEL; 2]; FRAMES];
        let mut callbacks = 0;
        let reference = oracle.render(request, &mut expected, &mut |context| {
            assert_eq!(context, COUNTER);
            callbacks += 1;
        });
        let (actual, costs) = self
            .call(
                self.descriptor.render,
                [STATE, REQUEST, PCM, if service { SERVICE | 1 } else { 0 }],
            )
            .unwrap();
        assert_eq!(actual, reference, "{request:?}");
        for (index, (word, expected)) in self
            .pcm
            .chunks_exact(4)
            .zip(expected.into_iter().flatten())
            .enumerate()
        {
            assert_eq!(
                word,
                expected.to_le_bytes(),
                "{request:?}, PCM word {index}"
            );
        }
        assert_eq!(
            u32::from_le_bytes(self.counter),
            if service { callbacks } else { 0 }
        );
        (actual, costs)
    }
}

fn read(name: &str) -> Vec<u8> {
    let path = std::env::var_os("SIGNAL_OVERLAY_DIR").expect("run scripts/signal-overlay.sh");
    std::fs::read(Path::new(&path).join(name)).unwrap()
}

#[test]
fn executes_modules_and_matches_host_pcm() {
    let sustained = read("sustained.bin");
    let finite = read("finite.bin");
    let mut machine = Machine::new();
    let mut init_cost = Costs::default();
    let mut render_cost = Costs::default();
    let mut render_calls = 0;
    machine.load(SUSTAINED, &sustained);
    let sustained_layout = machine.descriptor;
    for id in 1..=8 {
        let hz = if id <= 4 { 440 } else { 0 };
        let mut oracle = Oracle::new(SUSTAINED, id, hz).unwrap();
        init_cost.record(&machine.init(id, hz));
        if id == 1 {
            for _ in 0..=200 {
                let (result, costs) = machine.compare(&mut oracle, id, hz, 0, true);
                assert_eq!(result, FRAMES as u32);
                render_cost.record(&costs);
                render_calls += 1;
            }
            init_cost.record(&machine.init(id, hz));
            oracle = Oracle::new(SUSTAINED, id, hz).unwrap();
        }
        let retune = if id <= 4 { 20_000 } else { 0 };
        for (desired, hz, flags, service) in [
            (id, hz, PAUSE, true),
            (id, hz, 0, true),
            (id, hz, 0, false),
            (id, retune, 0, true),
            (id, retune, PAUSE, true),
            (id, hz, PAUSE, true),
            (99, 0, 0, true),
            (id, hz, 4, true),
            (id, hz, 0, true),
            (2, 20, 0, true),
            (2, 20_000, 0, true),
            (2, 20_000, STOP, true),
            (2, 20_000, 0, true),
        ] {
            let (_, costs) = machine.compare(&mut oracle, desired, hz, flags, service);
            render_cost.record(&costs);
            render_calls += 1;
        }
    }
    println!(
        "sustained: {} calls, state {}/{}, peak init {init_cost:?}, peak render {render_cost:?}",
        render_calls, sustained_layout.state_bytes, sustained_layout.state_align
    );

    machine.load(FINITE, &finite);
    // A previous family's state is not admitted after replacement.
    assert_eq!(
        machine
            .call(machine.descriptor.render, [STATE, REQUEST, PCM, 0])
            .unwrap()
            .0,
        BAD_STATE
    );
    let mut init_cost = Costs::default();
    let mut render_cost = Costs::default();
    let mut render_calls = 0;
    let mut source_frames = 0;
    for id in 9..=14 {
        let mut oracle = Oracle::new(FINITE, id, 0).unwrap();
        init_cost.record(&machine.init(id, 0));
        let retune = match id {
            9 => 10,
            10 => 11,
            11 => 9,
            12 => 13,
            13 => 12,
            _ => id,
        };
        let incompatible = if id == 9 { 12 } else { 1 };
        for (desired, hz, flags) in [
            (id, 0, 0),
            (id, 0, PAUSE),
            (retune, 0, PAUSE),
            (incompatible, 0, 0),
            (id, 440, 0),
            (retune, 0, 0),
        ] {
            let (result, costs) = machine.compare(&mut oracle, desired, hz, flags, true);
            if result != BAD_REQUEST {
                source_frames += result & 0xffff;
            }
            render_calls += 1;
            render_cost.record(&costs);
        }
        let mut reached_eof = false;
        for _ in 0..=3000 {
            let (result, costs) = machine.compare(&mut oracle, id, 0, 0, true);
            render_calls += 1;
            render_cost.record(&costs);
            source_frames += result & 0xffff;
            if result & DRAIN != 0 {
                reached_eof = true;
                break;
            }
        }
        assert!(reached_eof);
        assert_eq!(machine.compare(&mut oracle, id, 0, 0, true).0, DRAIN);
        render_calls += 1;
    }
    assert_eq!(source_frames, 3 * 96_000 + 2 * 480_000 + 1_440_000);
    let mut oracle = Oracle::new(FINITE, 9, 0).unwrap();
    machine.init(9, 0);
    for (flags, expected) in [(0, 480), (STOP, 480 | DRAIN), (0, DRAIN)] {
        let (actual, costs) = machine.compare(&mut oracle, 9, 0, flags, true);
        assert_eq!(actual, expected);
        render_calls += 1;
        render_cost.record(&costs);
    }
    println!(
        "finite: {render_calls} calls, {source_frames} source frames through EOF, state {}/{}; peak init {init_cost:?}, peak render {render_cost:?}",
        machine.descriptor.state_bytes, machine.descriptor.state_align
    );

    machine.load(SUSTAINED, &sustained);
    assert_eq!(machine.descriptor, sustained_layout);
    machine.init(1, 440);
    let mut oracle = Oracle::new(SUSTAINED, 1, 440).unwrap();
    machine.compare(&mut oracle, 1, 440, 0, true);
}

#[test]
fn rejects_invalid_images_and_requests_and_recovers_after_execution_fault() {
    let code = read("sustained.bin");
    for (offset, value) in [
        (0, 0),
        (4, VERSION + 1),
        (8, FINITE),
        (12, CAPACITY + 2),
        (16, 32),
        (16, 31),
        (20, CAPACITY + 1),
        (20, 33),
        (24, 0),
        (28, 3),
    ] {
        let mut corrupt = code.clone();
        corrupt[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        assert!(
            Image::parse(SUSTAINED, &corrupt).is_none(),
            "field at {offset}"
        );
    }
    assert!(Image::parse(SUSTAINED, &code[..code.len() - 1]).is_none());
    assert!(Image::parse(FINITE, &code).is_none());
    let mut machine = Machine::new();
    machine.load(SUSTAINED, &code);
    let Image {
        init,
        render,
        state_bytes,
        ..
    } = machine.descriptor;
    machine.state = vec![0; state_bytes as usize];
    for (args, status) in [
        ([STATE, state_bytes, 0, 0], BAD_REQUEST),
        ([STATE, state_bytes, 9, 0], BAD_REQUEST),
        ([STATE, state_bytes, 1, 19], BAD_REQUEST),
        ([STATE, state_bytes, 1, 20_001], BAD_REQUEST),
        ([STATE, state_bytes, 5, 440], BAD_REQUEST),
        ([STATE, state_bytes - 1, 1, 440], BAD_STORAGE),
        ([STATE + 1, state_bytes, 1, 440], BAD_STORAGE),
        ([0, state_bytes, 1, 440], BAD_STORAGE),
    ] {
        assert_eq!(machine.call(init, args).unwrap().0, status);
        assert!(machine.state.iter().all(|&byte| byte == 0));
    }
    let args = [STATE, REQUEST, PCM, SERVICE | 1];
    assert_eq!(machine.call(render, args).unwrap().0, BAD_STATE);
    machine.init(1, 440);
    let before = machine.state.clone();
    for args in [
        [0, REQUEST, PCM, 0],
        [STATE, REQUEST + 1, PCM, 0],
        [STATE, REQUEST, 0, 0],
    ] {
        assert_eq!(machine.call(render, args).unwrap().0, BAD_STORAGE);
    }
    assert_eq!(machine.state, before);

    let request = Request {
        id: 1,
        hz: 440,
        flags: 0,
        service_context: COUNTER,
    };
    machine.prepare(request);
    let offset = (render & !1) as usize;
    machine.code[offset..offset + 2].copy_from_slice(&0xde00_u16.to_le_bytes()); // UDF
    let error = machine.call(render, args).unwrap_err();
    assert!(error.contains("de00"), "{error}");
    assert_eq!(machine.state, before);
    assert_eq!(machine.pcm_written, 0);
    println!("injected instruction fault: {error}");

    machine.load(SUSTAINED, &code);
    machine.prepare(request);
    let error = machine
        .call(render, [STATE, REQUEST, PCM, RETURN + 3])
        .unwrap_err();
    assert!(error.contains("unmapped instruction fetch"), "{error}");
    assert_eq!(machine.pcm_written, 32 * 8);
    println!("injected refill callback fault after 32 frames: {error}");

    // The failed session is abandoned, including the partially written block.
    machine.load(SUSTAINED, &code);
    machine.init(1, 440);
    let mut oracle = Oracle::new(SUSTAINED, 1, 440).unwrap();
    machine.compare(&mut oracle, 1, 440, 0, true);
}
