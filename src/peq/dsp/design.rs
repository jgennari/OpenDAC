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
        let position = Position::new(hz, self.rate);
        let mut power = 1.0;
        for coeff in &self.coeff[..usize::from(self.count)] {
            power *= f64::from(position.power(coeff));
        }
        Some(DB_PER_POWER_NEPER * libm::log(power))
    }
}

/// Calculate an isolated stored band shape, including a disabled slot.
pub fn band_response_db(band: &Band, rate: u32, hz: f64) -> Option<f64> {
    if !band.valid(rate) || !(0.0..=f64::from(rate) * 0.5).contains(&hz) {
        return None;
    }
    let (coeff, _) = design(band, rate)?;
    Some(DB_PER_POWER_NEPER * libm::log(f64::from(Position::new(hz, rate).power(&coeff))))
}

fn nearest(value: f64) -> Option<i32> {
    let rounded = libm::round(value);
    (f64::from(i32::MIN)..=f64::from(i32::MAX))
        .contains(&rounded)
        .then_some(rounded as i32)
}

fn design(band: &Band, rate: u32) -> Option<(Coefficients, Seed)> {
    if band.gain == 0 {
        return Some((Coefficients::IDENTITY, Seed::default()));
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
        .map(|coeff| {
            let x = (1.0 - cosine.abs()) as f32;
            let seed = Seed {
                distance: x.copysign(cosine as f32),
                width: (2.0 * sine * alpha) as f32,
            };
            (coeff, seed)
        })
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
        Curve::new(coeff, self.edge_sign).power(self.edge_distance, self.imaginary_squared)
    }
}

/// Power in one half of the spectrum, using x = 1 - |cos(w)|. Keeping
/// separate coordinates for the two halves preserves resolution at both edges.
#[derive(Clone, Copy, Default)]
struct Curve {
    numerator: [f32; 3],
    denominator: [f32; 3],
}

impl Curve {
    fn terms(coeff: &Coefficients, sign: i64) -> ([i64; 3], [i64; 3]) {
        // Rotate by e^jw and form the endpoint real term before rounding.
        let [b0, b1, b2] = coeff.b.map(i64::from);
        let [f1, f2] = coeff.feedback.map(i64::from);
        let scale = 1i64 << coeff.bits;
        let b_outer = (b0 + b2) * sign;
        let a_outer = (scale - f2) * sign;
        (
            [b_outer + b1, b_outer, b0 - b2],
            [a_outer - f1, a_outer, scale + f2],
        )
    }

    fn new(coeff: &Coefficients, sign: i64) -> Self {
        let (b, a) = Self::terms(coeff, sign);
        let cache = |[edge, outer, imag]: [i64; 3]| {
            let imag = imag as f32;
            [edge as f32, outer as f32, imag * imag]
        };
        Self {
            numerator: cache(b),
            denominator: cache(a),
        }
    }

    fn power(&self, x: f32, sine_squared: f32) -> f32 {
        let magnitude = |[edge, outer, imag_squared]: [f32; 3]| {
            let real = edge - outer * x;
            real * real + imag_squared * sine_squared
        };
        magnitude(self.numerator) / magnitude(self.denominator)
    }

    fn extrema(coeff: &Coefficients, sign: i64) -> [f64; 2] {
        let (b, a) = Self::terms(coeff, sign);
        let quadratic = |[edge, outer, imag]: [i64; 3]| {
            let [edge, outer, imag] = [edge, outer, imag].map(i128::from);
            let imag_squared = imag * imag;
            [
                (edge * edge) as f64,
                (2 * (imag_squared - edge * outer)) as f64,
                (outer * outer - imag_squared) as f64,
            ]
        };
        let [b0, b1, b2] = quadratic(b);
        let [a0, a1, a2] = quadratic(a);
        // The cubic terms in N'D - D'N cancel.
        let c = b1 * a0 - b0 * a1;
        let b = 2.0 * (b2 * a0 - b0 * a2);
        let a = b2 * a1 - b1 * a2;
        if a == 0.0 {
            return [-c / b, f64::NAN];
        }
        let root = libm::sqrt(b * b - 4.0 * a * c);
        // Choose the sign that avoids subtracting nearly equal magnitudes.
        let q = -0.5 * (b + root.copysign(b));
        [q / a, c / q]
    }

    fn isolated_peak(coeff: &Coefficients) -> f64 {
        let mut peak: f64 = 0.0;
        for sign in [1, -1] {
            let (b, a) = Self::terms(coeff, sign);
            for x in [0.0, 1.0].into_iter().chain(Self::extrema(coeff, sign)) {
                if (0.0..=1.0).contains(&x) {
                    let magnitude = |[edge, outer, imag]: [i64; 3]| {
                        let real = edge as f64 - outer as f64 * x;
                        real * real + (imag as f64) * (imag as f64) * x * (2.0 - x)
                    };
                    peak = peak.max(magnitude(b) / magnitude(a));
                }
            }
        }
        peak
    }
}

/// Invalid profile values or a section that cannot be represented stably.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PrepareError {
    InvalidProfile,
    Coefficients,
}

/// Resumable coefficient design and headroom estimation. One call to
/// [`Self::poll`] designs one band, builds one section of the sweep, or
/// samples one cascade frequency. A single section has an analytic peak.
pub struct Preparation {
    profile: Profile,
    prepared: Prepared,
    slot: usize,
    seeds: [Seed; 10],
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
            seeds: [Seed::default(); 10],
            sweep: None,
        })
    }

    /// Returns the complete configuration once all work has finished.
    /// Drop this value to cancel an obsolete revision.
    pub fn poll(&mut self) -> Result<Option<Prepared>, PrepareError> {
        while self.slot < self.profile.bands.len() {
            let band = &self.profile.bands[self.slot];
            if band.enabled && band.gain != 0 {
                let (coeff, seed) =
                    design(band, self.prepared.rate).ok_or(PrepareError::Coefficients)?;
                let index = usize::from(self.prepared.count);
                self.prepared.coeff[index] = coeff;
                self.seeds[index] = seed;
                self.prepared.count += 1;
                self.slot += 1;
                return Ok(None);
            }
            self.slot += 1;
        }

        let (peak, prefix) = match self.prepared.count {
            0 => (1.0, 1.0),
            1 => {
                let peak = Curve::isolated_peak(&self.prepared.coeff[0]);
                (peak, peak)
            }
            _ => {
                let sweep = self.sweep.get_or_insert_with(Sweep::new);
                if sweep.poll(&self.prepared, &self.seeds) {
                    return Ok(None);
                }
                // Allow 0.0015 dB for finite sweep resolution.
                (
                    f64::from(sweep.peak) * 1.000_345_45,
                    f64::from(sweep.prefix),
                )
            }
        };
        self.prepared.peak_db = DB_PER_POWER_NEPER * libm::log(peak);
        if self.prepared.count != 0 {
            // Keep one extra bit above the largest measured prefix for
            // transients between the sampled sinusoidal peaks.
            self.prepared.shift = 3;
            let mut capacity = 1.0;
            while prefix > capacity && self.prepared.shift < TRIM_BITS as u8 {
                self.prepared.shift += 1;
                capacity *= 4.0;
            }
        }
        Ok(self.prepared.with_preamp(self.profile.preamp))
    }
}

#[derive(Clone, Copy, Default)]
struct Seed {
    distance: f32,
    width: f32,
}

// Each edge half has 18 baseline points, plus at most seven per section.
struct Sweep {
    sign: i64,
    curves: [Curve; 10],
    setup: usize,
    points: [f32; 88],
    len: usize,
    point: usize,
    peak: f32,
    prefix: f32,
    left: [f32; 2],
    middle: [f32; 2],
    refine: Option<Refine>,
    refine_prefix: bool,
}

impl Sweep {
    fn new() -> Self {
        Self {
            sign: 1,
            curves: [Curve::default(); 10],
            setup: 0,
            points: [0.0; 88],
            len: 0,
            point: 0,
            peak: 0.0,
            prefix: 1.0,
            left: [0.0; 2],
            middle: [0.0; 2],
            refine: None,
            refine_prefix: false,
        }
    }

    fn insert(&mut self, x: f32) {
        if !(0.0..=1.0).contains(&x) {
            return;
        }
        let index = self.points[..self.len].partition_point(|&point| point < x);
        // Coalesce the nominal and quantized centers when their separation
        // is negligible even relative to the narrowest supported bandwidth.
        let same = |point: f32| (point - x).abs() <= x * 0.000_01;
        if (index < self.len && same(self.points[index]))
            || (index > 0 && same(self.points[index - 1]))
        {
            return;
        }
        self.points.copy_within(index..self.len, index + 1);
        self.points[index] = x;
        self.len += 1;
    }

    fn add_section(&mut self, seed: Seed, coeff: &Coefficients) {
        if self.setup == 0 {
            self.insert(0.0);
            let mut x = 1.0;
            for _ in 0..17 {
                self.insert(x);
                x *= 0.5;
            }
        }
        self.curves[self.setup] = Curve::new(coeff, self.sign);
        for root in Curve::extrema(coeff, self.sign) {
            self.insert(root as f32);
        }

        // At a narrow section the nominal bandwidth in x is sin(w0)^2/Q.
        // Include the center and both shoulders even when boosts and cuts
        // move a cascade maximum away from the isolated extrema.
        let x = seed.distance.abs();
        let center = if seed.distance.is_sign_positive() == (self.sign == 1) {
            x
        } else {
            2.0 - x
        };
        for offset in [-1.5, -0.35, 0.0, 0.35, 1.5] {
            self.insert(center + offset * seed.width);
        }
    }

    fn sample(&mut self, x: f32, count: usize) -> [f32; 2] {
        let sine_squared = x * (2.0 - x);
        let mut power: f32 = 1.0;
        let mut prefix: f32 = 0.0;
        for curve in &self.curves[..count] {
            power *= curve.power(x, sine_squared);
            prefix = prefix.max(power);
        }
        self.peak = self.peak.max(power);
        self.prefix = self.prefix.max(prefix);
        [power, prefix]
    }

    fn poll(&mut self, prepared: &Prepared, seeds: &[Seed; 10]) -> bool {
        let count = usize::from(prepared.count);
        if self.setup < count {
            self.add_section(seeds[self.setup], &prepared.coeff[self.setup]);
            self.setup += 1;
            return true;
        }
        if let Some(refine) = self.refine.take() {
            let power = self.sample(refine.next(), count);
            self.refine = refine.update(power[usize::from(self.refine_prefix)]);
            return true;
        }
        if self.point == self.len {
            if self.sign == -1 {
                return false;
            }
            self.sign = -1;
            self.setup = 0;
            self.len = 0;
            self.point = 0;
            return true;
        }

        let power = self.sample(self.points[self.point], count);
        if self.point >= 2 {
            let bracketed = |i: usize| self.middle[i] > self.left[i] && self.middle[i] > power[i];
            // Leave room for a poorly sampled narrow maximum to overtake
            // the highest point already seen.
            let full = bracketed(0) && self.middle[0] >= self.peak * 0.8;
            let prefix = bracketed(1) && self.middle[1] >= self.prefix * 0.8;
            if full || prefix {
                self.refine = Some(Refine::new(
                    self.points[self.point - 2],
                    self.points[self.point],
                ));
                self.refine_prefix = !full;
            }
        }
        self.left = self.middle;
        self.middle = power;
        self.point += 1;
        true
    }
}

struct Refine {
    left: f32,
    right: f32,
    low: f32,
    high: f32,
    low_power: f32,
    high_power: f32,
    sample_low: bool,
    remaining: u8,
}

impl Refine {
    const RATIO: f32 = 0.618_034;

    fn new(left: f32, right: f32) -> Self {
        Self {
            left,
            right,
            low: right - (right - left) * Self::RATIO,
            high: left + (right - left) * Self::RATIO,
            low_power: 0.0,
            high_power: 0.0,
            sample_low: true,
            remaining: 11,
        }
    }

    fn next(&self) -> f32 {
        if self.sample_low { self.low } else { self.high }
    }

    fn update(mut self, power: f32) -> Option<Self> {
        if self.sample_low {
            self.low_power = power;
        } else {
            self.high_power = power;
        }
        self.remaining -= 1;
        if self.remaining == 0 {
            return None;
        }
        if self.remaining == 10 {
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
