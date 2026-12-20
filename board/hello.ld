/* Synthetic handoff. Only the RX image is loaded. */
ENTRY(Reset)
MEMORY {
    /* Private runtime code bank. No load segment or other application data. */
    CAL_RX (rx) : ORIGIN = 0x01030000, LENGTH = 192K
    STACK (rw) : ORIGIN = 0x03003000, LENGTH = 4K
    IMAGE (rx) : ORIGIN = 0x03050000, LENGTH = DEFINED(LIVE_PLAYER) ? 152K : (DEFINED(LIVE_FLAC) ? 96K : (DEFINED(LIVE_64) ? 64K : (DEFINED(LIVE_MENU) ? 32K : 16K)))
}
PHDRS {
    image PT_LOAD FLAGS(5);
}
SECTIONS {
    /* The recording-only experiment owns a prefix of the original stack page.
       Its state is initialized explicitly before running the stock instructions. */
    __stock_state = ORIGIN(STACK);
    __stack_floor = ORIGIN(STACK) + (DEFINED(STOCK_RECORD) ? 0x300 : 0);
    ASSERT(!DEFINED(STOCK_RECORD) || __stock_state == 0x03003000, "stock globals moved")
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

    /* Only the opt-in proof fills the last page. Ordinary images stay compact. */
    .high_page ORIGIN(IMAGE) + LENGTH(IMAGE) - 4096 : {
        KEEP(*(.high_page))
    } > IMAGE :image
    ASSERT(!(DEFINED(LIVE_64) || DEFINED(LIVE_PLAYER)) || SIZEOF(.high_page) == 4096, "missing high page")
    ASSERT(!DEFINED(LIVE_PLAYER) || ORIGIN(IMAGE) + LENGTH(IMAGE) <= 0x030766e4, "player RX exceeds stock M0")
    __scratch = ORIGIN(STACK) + LENGTH(STACK);
    __pcm_blocks = __scratch;
    __pcm_end = __pcm_blocks + 2 * 128 * 8;
    ASSERT((__pcm_blocks & 31) == 0 && __pcm_end <= __scratch + 16K, "bad PCM pool")
    ASSERT(!DEFINED(LIVE_64) || __scratch + 16K <= ORIGIN(IMAGE), "scratch overlaps RX")

    /* Opt-in native FLAC workspace in SYSRAM0. No loaded or zero-init segment. */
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
    ASSERT(!DEFINED(ENGINE_IRQ) || (DEFINED(LIVE_PLAYER)
        && __engine_psp_floor >= __scratch + 16K
        && __engine_psp_top <= __flac_frame
        && __engine_psp_top - __engine_psp_floor == 8K
        && (__engine_psp_top & 7) == 0), "bad IRQ player process stack")

    /* TXL2 borrows the inactive player PCM ring in the standalone diagnostic.
       The absolute bounds come from the firmware's actual storage layout. */
    ASSERT(DEFINED(__txl2_start) == DEFINED(__txl2_end), "incomplete TXL2 arena")
    ASSERT(!DEFINED(__txl2_start) || (DEFINED(LIVE_64) && !DEFINED(LIVE_FLAC)
        && !DEFINED(LIVE_PLAYER) && !DEFINED(STOCK_RECORD)), "TXL2 requires standalone RX64")
    ASSERT(!DEFINED(__txl2_start) || (__txl2_start >= __flac_ring && __txl2_end <= __flac_fat
        && __txl2_start < __txl2_end && (__txl2_start & 31) == 0), "TXL2 outside inactive PCM ring")

    .data : { *(.data .data.*) } > STACK :NONE
    .bss (NOLOAD) : { *(.bss .bss.* COMMON) } > STACK :NONE
    ASSERT(SIZEOF(.data) + SIZEOF(.bss) == 0, "mutable statics require startup support")
}
