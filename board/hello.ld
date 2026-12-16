/* Synthetic handoff. Only the RX image is loaded. */
ENTRY(Reset)
MEMORY {
    STACK (rw) : ORIGIN = 0x03003000, LENGTH = 4K
    IMAGE (rx) : ORIGIN = 0x03050000, LENGTH = 16K
}
PHDRS {
    image PT_LOAD FLAGS(5);
}
SECTIONS {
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

    .data : { *(.data .data.*) } > STACK :NONE
    .bss (NOLOAD) : { *(.bss .bss.* COMMON) } > STACK :NONE
    ASSERT(SIZEOF(.data) + SIZEOF(.bss) == 0, "mutable statics require startup support")
}
