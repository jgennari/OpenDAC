//! GPIO register constants and input decoding for the Rockchip RK NanoD.
//!
//! Bit indices refer to the SoC register layout. Pin availability and signal
//! assignments depend on the package and board wiring.

/// GPIO0 operational base address.
/// [Rockchip RK NanoD TRM v1.0, §19.3.4, p. 321](https://rockchip.fr/Rockchip%20RKNanoD%20TRM%20V1.0.pdf#page=321).
pub const GPIO0_BASE: u32 = 0x4016_0000;

/// GPIO1 operational base address.
/// [Rockchip RK NanoD TRM v1.0, §19.3.4, p. 321](https://rockchip.fr/Rockchip%20RKNanoD%20TRM%20V1.0.pdf#page=321).
pub const GPIO1_BASE: u32 = 0x4017_0000;

/// GPIO2 operational base address.
/// [Rockchip RK NanoD TRM v1.0, §19.3.4, p. 321](https://rockchip.fr/Rockchip%20RKNanoD%20TRM%20V1.0.pdf#page=321).
pub const GPIO2_BASE: u32 = 0x5003_0000;

/// Byte offset of the GPIO port data register from any GPIO base.
/// [Rockchip RK NanoD TRM v1.0, §19.3.4, p. 321](https://rockchip.fr/Rockchip%20RKNanoD%20TRM%20V1.0.pdf#page=321).
pub const GPIO_SWPORT_DR_OFFSET: u32 = 0x0000;

/// Byte offset of the GPIO port direction register from any GPIO base.
/// [Rockchip RK NanoD TRM v1.0, §19.3.4, p. 322](https://rockchip.fr/Rockchip%20RKNanoD%20TRM%20V1.0.pdf#page=322).
pub const GPIO_SWPORT_DDR_OFFSET: u32 = 0x0004;

/// Byte offset of the read-only GPIO external port register from any GPIO base.
/// [Rockchip RK NanoD TRM v1.0, §19.3.1–§19.3.3, p. 321](https://rockchip.fr/Rockchip%20RKNanoD%20TRM%20V1.0.pdf#page=321).
pub const GPIO_EXT_PORT_OFFSET: u32 = 0x0050;

/// Decodes the level of an input-configured GPIO from a `GPIO_EXT_PORT` snapshot.
///
/// Returns `Some(true)` for high, `Some(false)` for low, and `None` for a bit
/// index outside `0..=31`.
/// [Rockchip RK NanoD TRM v1.0, §19.3.4, p. 323](https://rockchip.fr/Rockchip%20RKNanoD%20TRM%20V1.0.pdf#page=323).
pub const fn gpio_input_level(snapshot: u32, bit: u8) -> Option<bool> {
    if bit < 32 {
        Some((snapshot & (1 << bit)) != 0)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gpio_register_addresses_match_trm() {
        assert_eq!(GPIO0_BASE + GPIO_EXT_PORT_OFFSET, 0x4016_0050);
        assert_eq!(GPIO1_BASE + GPIO_EXT_PORT_OFFSET, 0x4017_0050);
        assert_eq!(GPIO2_BASE + GPIO_EXT_PORT_OFFSET, 0x5003_0050);
        assert_eq!(GPIO2_BASE + GPIO_SWPORT_DR_OFFSET, 0x5003_0000);
        assert_eq!(GPIO2_BASE + GPIO_SWPORT_DDR_OFFSET, 0x5003_0004);
    }

    #[test]
    fn gpio_input_level_selects_each_bit() {
        for bit in 0..32 {
            let mask = 1u32 << bit;
            assert_eq!(gpio_input_level(mask, bit), Some(true));
            assert_eq!(gpio_input_level(!mask, bit), Some(false));
        }
    }

    #[test]
    fn gpio_input_level_rejects_out_of_range_indices() {
        assert_eq!(gpio_input_level(u32::MAX, 32), None);
        assert_eq!(gpio_input_level(u32::MAX, u8::MAX), None);
    }
}
