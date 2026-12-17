/* Synthetic handoff. Only the RX image is loaded. */
ENTRY(Reset)
MEMORY {
    STACK (rw) : ORIGIN = 0x03003000, LENGTH = 4K
    IMAGE (rx) : ORIGIN = 0x03050000, LENGTH = DEFINED(LIVE_64) ? 64K : (DEFINED(LIVE_MENU) ? 32K : 16K)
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

    /* Only the opt-in proof fills the last page. Ordinary images stay compact. */
    .high_page ORIGIN(IMAGE) + LENGTH(IMAGE) - 4096 : {
        KEEP(*(.high_page))
    } > IMAGE :image
    ASSERT(!DEFINED(LIVE_64) || SIZEOF(.high_page) == 4096, "missing high page")
    __scratch = ORIGIN(STACK) + LENGTH(STACK);
    __pcm_blocks = __scratch;
    __pcm_end = __pcm_blocks + 2 * 128 * 8;
    ASSERT((__pcm_blocks & 31) == 0 && __pcm_end <= __scratch + 16K, "bad PCM pool")
    ASSERT(!DEFINED(LIVE_64) || __scratch + 16K <= ORIGIN(IMAGE), "scratch overlaps RX")

    .data : { *(.data .data.*) } > STACK :NONE
    .bss (NOLOAD) : { *(.bss .bss.* COMMON) } > STACK :NONE
    ASSERT(SIZEOF(.data) + SIZEOF(.bss) == 0, "mutable statics require startup support")
}
