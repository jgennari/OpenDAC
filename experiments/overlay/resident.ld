ENTRY(_start)
MEMORY {
  RESIDENT (rx) : ORIGIN = 0x03050000, LENGTH = 8K
}
SECTIONS {
  .text : { KEEP(*(.text._start)) *(.text .text.*) } > RESIDENT
  .rodata : { *(.rodata .rodata.*) } > RESIDENT
  .writable : {
    *(.data .data.* .bss .bss.* COMMON .got .got.*)
  } > RESIDENT
  /DISCARD/ : { *(.ARM.exidx*) *(.ARM.extab*) }

  ASSERT(_start == ORIGIN(RESIDENT) + 1, "unexpected resident entry")
  ASSERT(SIZEOF(.writable) == 0, "resident startup does not initialize data")
}
