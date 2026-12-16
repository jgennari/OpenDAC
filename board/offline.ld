/* Synthetic loader contract for the emulator only. No reset alias or IRQs. */
ENTRY(Reset)
MEMORY {
    RESULT (rw) : ORIGIN = 0x03000000, LENGTH = 4
    STACK  (rw) : ORIGIN = 0x03003000, LENGTH = 4K
    IMAGE  (rx) : ORIGIN = 0x03050000, LENGTH = 16K
}
PHDRS {
    image PT_LOAD FLAGS(5);
    result PT_LOAD FLAGS(6);
}
SECTIONS {
    .vectors : {
        LONG(ORIGIN(STACK) + LENGTH(STACK))
        LONG(Reset)
    } > IMAGE :image
    .text : { *(.text .text.*) } > IMAGE :image
    .rodata : { *(.rodata .rodata.*) } > IMAGE :image
    .ARM.exidx : { *(.ARM.exidx*) } > IMAGE :image

    .marker (NOLOAD) : { KEEP(*(.marker)) } > RESULT :result
    ASSERT(SIZEOF(.marker) == 4, "expected one result word")
    /* No runtime to copy initialized data or clear static storage. */
    .data : { *(.data .data.*) } > RESULT :result
    .bss (NOLOAD) : { *(.bss .bss.* COMMON) } > RESULT :result
    ASSERT(SIZEOF(.data) + SIZEOF(.bss) == 0, "mutable statics require startup support")
}
