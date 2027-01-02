ENTRY(Reset)
SECTIONS {
    . = 0x03050000;
    .vectors : { KEEP(*(.vectors)) }
    ASSERT(SIZEOF(.vectors) == 1024, "vector size")
    .text : { *(.text .text.*) }
    .rodata : { *(.rodata .rodata.*) }
    .mutable : { *(.data .data.* .bss .bss.*) }
    ASSERT(SIZEOF(.mutable) == 0, "no mutable statics")
    /DISCARD/ : { *(.ARM.exidx*) }
}
