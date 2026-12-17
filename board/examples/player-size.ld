/* Synthetic size-probe layout using the established image and stack origins. */
ENTRY(Reset)
MEMORY {
    IMAGE (rx) : ORIGIN = 0x03050000, LENGTH = 256K
    RAM   (rw) : ORIGIN = 0x03000000, LENGTH = 320K
    /* A reference window for the report. The probe does not allocate it. */
    STACK (rw) : ORIGIN = 0x03003000, LENGTH = 4K
}
PHDRS {
    image PT_LOAD FLAGS(5);
    ram   PT_LOAD FLAGS(6);
}
SECTIONS {
    .vectors : {
        __image_start = .;
        LONG(ORIGIN(STACK) + LENGTH(STACK))
        LONG(Reset)
    } > IMAGE :image
    .text : { *(.text .text.*) } > IMAGE :image
    .rodata : { *(.rodata .rodata.*) } > IMAGE :image
    .ARM.exidx : { *(.ARM.exidx*) } > IMAGE :image
    __image_end = .;

    .bss (NOLOAD) : {
        __ram_start = .;
        *(.bss .bss.* COMMON)
        __ram_end = .;
    } > RAM :ram
    __stack_floor = ORIGIN(STACK);
    __stack_top = ORIGIN(STACK) + LENGTH(STACK);
    .data : { *(.data .data.*) } > RAM :NONE
    ASSERT(SIZEOF(.data) == 0, "size probe has initialized writable data")
}
