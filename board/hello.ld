/* Synthetic handoff. Only the RX image is loaded. */
ENTRY(Reset)
NATIVE_PLAYER = DEFINED(LIVE_NATIVE_RX_KIB);
MEMORY {
    /* Private runtime code bank. No load segment or other application data. */
    CAL_RX (rx) : ORIGIN = 0x01030000, LENGTH = 192K
    STACK (rw) : ORIGIN = 0x03003000, LENGTH = 4K
    IMAGE (rx) : ORIGIN = 0x03050000, LENGTH = NATIVE_PLAYER ? (LIVE_NATIVE_RX_KIB * 1024) : 152K
}
PHDRS {
    image PT_LOAD FLAGS(5);
}
SECTIONS {
    __stack_floor = ORIGIN(STACK);
    .vectors : {
        __vectors = .;
        LONG(ORIGIN(STACK) + LENGTH(STACK))
        LONG(Reset)
        KEEP(*(.exceptions))
    } > IMAGE :image
    ASSERT(SIZEOF(.vectors) == 1024 && (__vectors & 1023) == 0, "invalid vector table")
    .text : { *(.text .text.*) } > IMAGE :image
    .rodata : { *(.rodata .rodata.*) } > IMAGE :image
    .ARM.exidx : { *(.ARM.exidx*) } > IMAGE :image

    /* CAL stages a duplicate of low RX at a fixed delta. Its PC-relative
       calls, literals and tables keep their original layout. No extra load. */
    __cal_rx_source = ORIGIN(IMAGE);
    __cal_rx_limit = ORIGIN(IMAGE) + LENGTH(IMAGE) - 4096;
    __cal_rx_base = ORIGIN(CAL_RX);
    __cal_rx_end = __cal_rx_base + (__cal_rx_limit - __cal_rx_source);
    ASSERT(__cal_rx_end < ORIGIN(CAL_RX) + LENGTH(CAL_RX), "CAL RX copy exceeds HIGHRAM1")
    ASSERT((__cal_rx_base - __cal_rx_source) % 4096 == 0, "CAL RX copy changes alignment")

    /* The startup proof occupies the final page. */
    .high_page ORIGIN(IMAGE) + LENGTH(IMAGE) - 4096 : {
        KEEP(*(.high_page))
    } > IMAGE :image
    ASSERT(SIZEOF(.high_page) == 4096, "missing high page")
    ASSERT(NATIVE_PLAYER == DEFINED(ENGINE_IRQ), "RX profile disagrees with IRQ engine")
    ASSERT(!NATIVE_PLAYER || LIVE_NATIVE_RX_KIB * 1024 == LENGTH(IMAGE), "bad native RX size")
    ASSERT(NATIVE_PLAYER || ORIGIN(IMAGE) + LENGTH(IMAGE) <= 0x030766e4, "player RX exceeds stock M0")
    ASSERT(ORIGIN(IMAGE) + LENGTH(IMAGE) + 64K <= 0x03090000, "player RX overlaps SYSRAM1 top guard")
    __scratch = ORIGIN(STACK) + LENGTH(STACK);
    __pcm_blocks = __scratch;
    __pcm_end = __pcm_blocks + 2 * 128 * 8;
    ASSERT((__pcm_blocks & 31) == 0 && __pcm_end <= __scratch + 16K, "bad PCM pool")
    ASSERT(__scratch + 16K <= ORIGIN(IMAGE), "scratch overlaps RX")

    /* FLAC workspace in SYSRAM0. No loaded or zero-init segment. */
    __flac_frame = 0x03010000;
    __flac_ring = __flac_frame + 37K;
    __flac_fat = __flac_ring + 32K;
    __flac_end = __flac_fat + 2K;
    ASSERT((__flac_frame & 31) == 0 && __flac_frame >= __scratch + 16K && __flac_end <= ORIGIN(IMAGE), "bad FLAC workspace")

    /* USB personalities and the local decoder never own the codec arena together. */
    __usb_work = __flac_frame;
    ASSERT((__usb_work & 31) == 0 && __usb_work + 2K <= __flac_ring, "bad USB workspace")

    /* The IRQ player uses PSP for Thread mode and the vector's MSP for
       exceptions. The existing CAL marker abuts this range from below. */
    PROVIDE(__engine_psp_floor = 0x03008000);
    PROVIDE(__engine_psp_top = 0x0300a000);
    ASSERT(!DEFINED(ENGINE_IRQ) || (__engine_psp_floor >= __scratch + 16K
        && __engine_psp_top <= __flac_frame
        && __engine_psp_top - __engine_psp_floor == 8K
        && (__engine_psp_top & 7) == 0), "bad IRQ player process stack")

    ASSERT(!DEFINED(LIVE_NATIVE_PROBE_PAGE) || LIVE_NATIVE_PROBE_PAGE == ADDR(.high_page), "native proof page mismatch")

    .data : { *(.data .data.*) } > STACK :NONE
    .bss (NOLOAD) : { *(.bss .bss.* COMMON) } > STACK :NONE
    ASSERT(SIZEOF(.data) + SIZEOF(.bss) == 0, "mutable statics require startup support")
}
