//! Battery observations and evidence-gated display state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Supply {
    #[default]
    Battery,
    Usb,
    Charging,
    Full,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Battery {
    pub supply: Supply,
    /// Factory threshold band from zero to four, when fresh.
    pub level: Option<u8>,
    pub low: bool,
    /// Available only with independent calibration.
    pub percent: Option<u8>,
}
