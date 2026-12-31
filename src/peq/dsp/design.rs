use super::{COEFF_BITS, Coefficients, TRIM_BITS, UNITY};
use crate::peq::{Band, Kind, Profile};
use core::f64::consts::{FRAC_PI_2, LN_10, PI, TAU};

const DB_PER_POWER_NEPER: f64 = 10.0 / LN_10;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Headroom {
    /// Filter-only peak over DC through Nyquist.
    pub peak_db: f64,
    /// Positive attenuation in tenths of a decibel, including the 1 dB reserve.
    pub required_tenths: u16,
}

impl Headroom {
    pub fn limited(self) -> bool {
        self.required_tenths > 240
    }

    pub fn net_db(self, preamp: i16) -> f64 {
        self.peak_db + f64::from(preamp) / 10.0
    }
}

/// A complete configuration at one output rate. Coefficients are shared by the
/// graph, headroom estimator and fixed-point render loop.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Prepared {
    pub(super) coeff: [Coefficients; 10],
    pub(super) count: u8,
    pub(super) shift: u8,
    pub(super) trim: i32,
    rate: u32,
    peak_db: f64,
}

impl Prepared {
    pub const BYPASS: Self = Self {
        coeff: [Coefficients::IDENTITY; 10],
        count: 0,
        shift: 0,
        trim: UNITY,
        rate: 0,
        peak_db: 0.0,
    };

    /// Validate all slots, design the active filters and estimate their headroom.
    /// Run outside the audio deadline and reuse the result for graph queries.
    pub fn new(profile: &Profile, rate: u32) -> Option<Self> {
        let mut preparation = Preparation::new(profile, rate).ok()?;
        loop {
            if let Some(prepared) = preparation.poll().ok()? {
                return Some(prepared);
            }
        }
    }

    /// Change only the linear trim. Use [`Self::BYPASS`] with an approved
    /// attenuation to prepare a dry or disabled path.
    pub fn with_preamp(self, preamp: i16) -> Option<Self> {
        if !(-240..=120).contains(&preamp) {
            return None;
        }
        let gain = libm::exp(f64::from(preamp) * (LN_10 / 200.0));
        Some(Self {
            trim: nearest(gain * f64::from(UNITY))?,
            ..self
        })
    }

    /// Fixed-width render payload for a peer core. Word 0 packs the section
    /// count and input shift, word 1 holds Q29 trim, and each section holds
    /// three feedforward values, two feedback values and its Q format.
    pub fn render_words(&self) -> [i32; 62] {
        let mut words = [0; 62];
        words[0] = i32::from(self.count) | (i32::from(self.shift) << 8);
        words[1] = self.trim;
        for (coeff, out) in self.coeff.iter().zip(words[2..].as_chunks_mut::<6>().0) {
            let [b0, b1, b2] = coeff.b;
            let [f1, f2] = coeff.feedback;
            *out = [b0, b1, b2, f1, f2, coeff.bits as i32];
        }
        words
    }

    /// Rebuild only the render data. The peer must use a bank produced by
    /// the trusted coefficient designer, at the negotiated output rate.
    pub fn from_render_words(words: &[i32; 62]) -> Option<Self> {
        let count = words[0] as u8;
        let shift = (words[0] >> 8) as u8;
        if words[0] >> 16 != 0
            || count > 10
            || u32::from(shift) > TRIM_BITS
            || words[1] <= 0
            || (count == 0 && shift != 0)
            || (count != 0 && shift < 3)
        {
            return None;
        }
        let mut prepared = Self::BYPASS;
        prepared.count = count;
        prepared.shift = shift;
        prepared.trim = words[1];
        for (coeff, &[b0, b1, b2, f1, f2, bits]) in prepared.coeff[..usize::from(count)]
            .iter_mut()
            .zip(words[2..].as_chunks::<6>().0)
        {
            if !(28..=COEFF_BITS as i32).contains(&bits) {
                return None;
            }
            *coeff = Coefficients {
                b: [b0, b1, b2],
                feedback: [f1, f2],
                bits: bits as u32,
            };
        }
        Some(prepared)
    }

    /// Construct a trim-only safety bank from a validated Q29 attenuation.
    pub fn from_safety_trim(trim: i32) -> Option<Self> {
        (1..=UNITY).contains(&trim).then_some(Self {
            trim,
            ..Self::BYPASS
        })
    }

    pub const fn render_trim(&self) -> i32 {
        self.trim
    }

    pub const fn render_sections(&self) -> u8 {
        self.count
    }

    pub fn headroom(&self) -> Headroom {
        Headroom {
            peak_db: self.peak_db,
            required_tenths: libm::ceil((self.peak_db + 1.0) * 10.0).max(0.0) as u16,
        }
    }

    /// Filter-only response for frequencies from DC to Nyquist, inclusive.
    pub fn response_db(&self, hz: f64) -> Option<f64> {
        let upper = if self.rate == 0 {
            f64::MAX
        } else {
            f64::from(self.rate) * 0.5
        };
        if !(0.0..=upper).contains(&hz) {
            return None;
        }
        if self.count == 0 {
            return Some(0.0);
        }
        let mut prefix = 1.0;
        Some(DB_PER_POWER_NEPER * libm::log(self.power(hz, &mut prefix)))
    }

    fn power(&self, hz: f64, prefix: &mut f64) -> f64 {
        let position = Position::new(hz, self.rate);
        let mut power = 1.0;
        for coeff in &self.coeff[..usize::from(self.count)] {
            power *= f64::from(position.power(coeff));
            *prefix = prefix.max(power);
        }
        power
    }
}

/// Calculate an isolated stored band shape, including a disabled slot.
pub fn band_response_db(band: &Band, rate: u32, hz: f64) -> Option<f64> {
    if !band.valid(rate) || !(0.0..=f64::from(rate) * 0.5).contains(&hz) {
        return None;
    }
    let coeff = design(band, rate)?;
    Some(DB_PER_POWER_NEPER * libm::log(f64::from(Position::new(hz, rate).power(&coeff))))
}

fn nearest(value: f64) -> Option<i32> {
    let rounded = libm::round(value);
    (f64::from(i32::MIN)..=f64::from(i32::MAX))
        .contains(&rounded)
        .then_some(rounded as i32)
}

fn design(band: &Band, rate: u32) -> Option<Coefficients> {
    if band.gain == 0 {
        return Some(Coefficients::IDENTITY);
    }

    let root_a = libm::exp(f64::from(band.gain) * (LN_10 / 800.0));
    let a = root_a * root_a;
    let w = TAU * f64::from(band.hz) / f64::from(rate);
    let sine = sine_half(w.min(PI - w));
    let cosine = sine_half(FRAC_PI_2 - w);
    // Shelf Q sets the denominator damping through the same alpha as Peak.
    // It is the RBJ shelf with alpha specified directly, rather than slope S.
    let alpha = sine * 50.0 / f64::from(band.q);
    let (b, denominator) = match band.kind {
        Kind::Peak => (
            [1.0 + alpha * a, -2.0 * cosine, 1.0 - alpha * a],
            [1.0 + alpha / a, -2.0 * cosine, 1.0 - alpha / a],
        ),
        Kind::LowShelf | Kind::HighShelf => {
            let sum = a + 1.0;
            let diff = a - 1.0;
            let beta = 2.0 * root_a * alpha;
            let (b_sign, a_sign) = if band.kind == Kind::LowShelf {
                (-1.0, 1.0)
            } else {
                (1.0, -1.0)
            };
            let b_outer = sum + b_sign * diff * cosine;
            let a_outer = sum + a_sign * diff * cosine;
            (
                [
                    a * (b_outer + beta),
                    -2.0 * b_sign * a * (diff + b_sign * sum * cosine),
                    a * (b_outer - beta),
                ],
                [
                    a_outer + beta,
                    -2.0 * a_sign * (diff + a_sign * sum * cosine),
                    a_outer - beta,
                ],
            )
        }
    };
    (28..=COEFF_BITS)
        .rev()
        .find_map(|bits| quantize(b, denominator, bits))
}

fn quantize(b: [f64; 3], denominator: [f64; 3], bits: u32) -> Option<Coefficients> {
    let unity = 1 << bits;
    let scale = f64::from(unity) / denominator[0];
    let a1 = nearest(denominator[1] * scale)?;
    let a2 = nearest(denominator[2] * scale)?;
    // Strict Jury conditions for the quantized denominator.
    let denominator_sum = i64::from(unity) + i64::from(a2);
    if a2.unsigned_abs() >= unity as u32 || denominator_sum <= i64::from(a1).abs() {
        return None;
    }
    let mut b0 = nearest(b[0] * scale)?;
    let mut b1 = nearest(b[1] * scale)?;
    let mut b2 = nearest(b[2] * scale)?;
    // Fit both endpoints to the quantized denominator. At bass and near
    // Nyquist the transfer function can otherwise amplify tiny coefficient
    // rounding errors through cancellation of nearly equal terms.
    let dc = (b[0] + b[1] + b[2]) / (denominator[0] + denominator[1] + denominator[2]);
    let nyquist = (b[0] - b[1] + b[2]) / (denominator[0] - denominator[1] + denominator[2]);
    let dc_error = libm::round(dc * (denominator_sum + i64::from(a1)) as f64) as i64
        - (i64::from(b0) + i64::from(b1) + i64::from(b2));
    let nyquist_error = libm::round(nyquist * (denominator_sum - i64::from(a1)) as f64) as i64
        - (i64::from(b0) - i64::from(b1) + i64::from(b2));
    let outer = (dc_error + nyquist_error) / 2;
    let middle = dc_error - outer;
    b0 = i32::try_from(i64::from(b0) + outer / 2).ok()?;
    b1 = i32::try_from(i64::from(b1) + middle).ok()?;
    b2 = i32::try_from(i64::from(b2) + outer - outer / 2).ok()?;
    Some(Coefficients {
        b: [b0, b1, b2],
        feedback: [-a1, -a2],
        bits,
    })
}

// Sine Taylor polynomial on -pi/2..pi/2. The omitted term is below 5e-13
// in this interval, sufficient for quantizing sections with 30 fraction bits.
fn sine_half(x: f64) -> f64 {
    let x2 = x * x;
    let mut sum = 1.0 / 355_687_428_096_000.0;
    for coefficient in [
        -1.0 / 1_307_674_368_000.0,
        1.0 / 6_227_020_800.0,
        -1.0 / 39_916_800.0,
        1.0 / 362_880.0,
        -1.0 / 5_040.0,
        1.0 / 120.0,
        -1.0 / 6.0,
        1.0,
    ] {
        sum = coefficient + x2 * sum;
    }
    x * sum
}

struct Position {
    edge_sign: i64,
    edge_distance: f32,
    imaginary_squared: f32,
}

impl Position {
    fn new(hz: f64, rate: u32) -> Self {
        let nyquist = f64::from(rate) * 0.5;
        let complement = nyquist - hz;
        let sine = sine_half(FRAC_PI_2 * hz.min(complement) / nyquist);
        let t = (sine * sine) as f32;
        Self {
            edge_sign: if hz <= complement { 1 } else { -1 },
            edge_distance: 2.0 * t,
            imaginary_squared: 4.0 * t * (1.0 - t),
        }
    }

    fn power(&self, coeff: &Coefficients) -> f32 {
        // Rotate by e^jw. Form the exact integer value at the nearest
        // endpoint before rounding. A direct f32 polynomial near an edge
        // loses precision through subtraction of large, nearly equal terms.
        let [b0, b1, b2] = coeff.b.map(i64::from);
        let [f1, f2] = coeff.feedback.map(i64::from);
        let scale = 1i64 << coeff.bits;
        let b_outer = (b0 + b2) * self.edge_sign;
        let a_outer = (scale - f2) * self.edge_sign;
        let b_real = (b_outer + b1) as f32 - b_outer as f32 * self.edge_distance;
        let a_real = (a_outer - f1) as f32 - a_outer as f32 * self.edge_distance;
        let b_imag = (b0 - b2) as f32;
        let a_imag = (scale + f2) as f32;
        (b_real * b_real + b_imag * b_imag * self.imaginary_squared)
            / (a_real * a_real + a_imag * a_imag * self.imaginary_squared)
    }
}

/// Invalid profile values or a section that cannot be represented stably.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PrepareError {
    InvalidProfile,
    Coefficients,
}

/// Resumable coefficient design and headroom estimation. One call to
/// [`Self::poll`] designs at most one band or samples at most one frequency.
pub struct Preparation {
    profile: Profile,
    prepared: Prepared,
    slot: usize,
    sweep: Option<Sweep>,
}

impl Preparation {
    pub fn new(profile: &Profile, rate: u32) -> Result<Self, PrepareError> {
        if !profile.valid(rate) {
            return Err(PrepareError::InvalidProfile);
        }
        Ok(Self {
            profile: *profile,
            prepared: Prepared {
                rate,
                ..Prepared::BYPASS
            },
            slot: 0,
            sweep: None,
        })
    }

    /// Returns the complete configuration once all work has finished.
    /// Drop this value to cancel an obsolete revision.
    pub fn poll(&mut self) -> Result<Option<Prepared>, PrepareError> {
        if self.slot < self.profile.bands.len() {
            let band = &self.profile.bands[self.slot];
            if band.enabled && band.gain != 0 {
                let coeff = design(band, self.prepared.rate).ok_or(PrepareError::Coefficients)?;
                self.prepared.coeff[usize::from(self.prepared.count)] = coeff;
                self.prepared.count += 1;
            }
            self.slot += 1;
            return Ok(None);
        }

        if self.prepared.count != 0 {
            let sweep = self
                .sweep
                .get_or_insert_with(|| Sweep::new(self.prepared.rate));
            if sweep.poll(&self.prepared, &self.profile) {
                return Ok(None);
            }
            self.prepared.peak_db = DB_PER_POWER_NEPER * libm::log(sweep.peak);
            // Keep one extra bit above the largest measured prefix for
            // transients between the sampled sinusoidal peaks.
            self.prepared.shift = 3;
            let mut capacity = 1.0;
            while sweep.prefix > capacity && self.prepared.shift < TRIM_BITS as u8 {
                self.prepared.shift += 1;
                capacity *= 4.0;
            }
        }
        let prepared = self.prepared.with_preamp(self.profile.preamp);
        Ok(prepared)
    }
}

struct Sweep {
    nyquist: f64,
    ratio: f64,
    edge: f64,
    peak: f64,
    prefix: f64,
    grid: u8,
    point: u16,
    center: f64,
    width: f64,
    left: (f64, f64),
    middle: (f64, f64),
    refine: Option<Refine>,
}

impl Sweep {
    fn new(rate: u32) -> Self {
        let nyquist = f64::from(rate) * 0.5;
        Self {
            nyquist,
            ratio: libm::exp(libm::log(nyquist / 5.0) / 256.0),
            edge: 5.0,
            peak: 0.0,
            prefix: 1.0,
            grid: 0,
            point: 0,
            center: 0.0,
            width: 0.0,
            left: (0.0, 0.0),
            middle: (0.0, 0.0),
            refine: None,
        }
    }

    fn sample(&mut self, prepared: &Prepared, hz: f64) -> f64 {
        let power = prepared.power(hz, &mut self.prefix);
        self.peak = self.peak.max(power);
        power
    }

    fn poll(&mut self, prepared: &Prepared, profile: &Profile) -> bool {
        if let Some(refine) = self.refine.take() {
            let hz = refine.next();
            let power = self.sample(prepared, hz);
            self.refine = refine.update(power);
            return true;
        }

        let (hz, last) = match self.grid {
            0 => (self.nyquist * f64::from(self.point) / 128.0, 128),
            1 | 2 => {
                let hz = self.edge.min(self.nyquist);
                self.edge *= self.ratio;
                (
                    if self.grid == 1 {
                        hz
                    } else {
                        self.nyquist - hz
                    },
                    256,
                )
            }
            3..=12 => {
                if self.point == 0 {
                    let band = &profile.bands[usize::from(self.grid - 3)];
                    if !band.enabled || band.gain == 0 {
                        self.advance();
                        return true;
                    }
                    self.center = f64::from(band.hz);
                    let w = PI * self.center / self.nyquist;
                    self.width =
                        sine_half(w.min(PI - w)) * self.nyquist * 100.0 / (PI * f64::from(band.q));
                }
                let hz = self.center + (f64::from(self.point) - 12.0) * self.width * 0.25;
                (hz.max(0.0).min(self.nyquist), 24)
            }
            _ => return false,
        };

        let power = self.sample(prepared, hz);
        if self.point >= 2 && self.middle.1 > self.left.1 && self.middle.1 > power {
            self.refine = Some(Refine::new(self.left.0.min(hz), self.left.0.max(hz)));
        }
        self.left = self.middle;
        self.middle = (hz, power);
        if self.point == last {
            self.advance();
        } else {
            self.point += 1;
        }
        true
    }

    fn advance(&mut self) {
        self.grid += 1;
        self.point = 0;
        self.edge = 5.0;
    }
}

struct Refine {
    left: f64,
    right: f64,
    low: f64,
    high: f64,
    low_power: f64,
    high_power: f64,
    sample_low: bool,
    remaining: u8,
}

impl Refine {
    const RATIO: f64 = 0.618_033_988_749_894_9;

    fn new(left: f64, right: f64) -> Self {
        Self {
            left,
            right,
            low: right - (right - left) * Self::RATIO,
            high: left + (right - left) * Self::RATIO,
            low_power: 0.0,
            high_power: 0.0,
            sample_low: true,
            remaining: 18,
        }
    }

    fn next(&self) -> f64 {
        if self.sample_low { self.low } else { self.high }
    }

    fn update(mut self, power: f64) -> Option<Self> {
        if self.sample_low {
            self.low_power = power;
        } else {
            self.high_power = power;
        }
        self.remaining -= 1;
        if self.remaining == 0 {
            return None;
        }
        if self.remaining == 17 {
            self.sample_low = false;
        } else if self.low_power < self.high_power {
            self.left = self.low;
            self.low = self.high;
            self.low_power = self.high_power;
            self.high = self.left + (self.right - self.left) * Self::RATIO;
            self.sample_low = false;
        } else {
            self.right = self.high;
            self.high = self.low;
            self.high_power = self.low_power;
            self.low = self.right - (self.right - self.left) * Self::RATIO;
            self.sample_low = true;
        }
        Some(self)
    }
}
