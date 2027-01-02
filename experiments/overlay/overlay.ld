ENTRY(overlay_entry)
MEMORY {
  WINDOW (rx) : ORIGIN = 0x03022000, LENGTH = 4K
}
SECTIONS {
  .overlay : {
    KEEP(*(.text.overlay_entry))
    *(.text .text.* .rodata .rodata.*)
  } > WINDOW
  .writable : {
    *(.data .data.* .bss .bss.* COMMON .got .got.*)
  } > WINDOW
  /DISCARD/ : { *(.ARM.exidx*) *(.ARM.extab*) }

  ASSERT(overlay_entry == ORIGIN(WINDOW) + 1, "entry must be at window start in Thumb state")
  ASSERT(SIZEOF(.overlay) >= 2, "overlay has no instructions")
  ASSERT(SIZEOF(.writable) == 0, "overlay requires writable storage")
}
