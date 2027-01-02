ENTRY(signal_init)
MEMORY {
  WINDOW (rx) : ORIGIN = 0x03018000, LENGTH = 16K
}
PHDRS {
  image PT_LOAD FLAGS(5);
}
SECTIONS {
  .signal : {
    LONG(0x31474953)
    LONG(1)
    LONG(signal_family)
    LONG(SIZEOF(.signal))
    LONG(signal_init - ORIGIN(WINDOW))
    LONG(signal_render - ORIGIN(WINDOW))
    KEEP(*(.signal.state))
    . = ALIGN(4);
    KEEP(*(.text.signal.init))
    KEEP(*(.text.signal.render))
    *(.text .text.* .rodata .rodata.*)
    . = ALIGN(2);
  } > WINDOW :image
  .writable : {
    *(.data .data.* .bss .bss.* COMMON .got .got.* .sdata* .sbss* .tdata* .tbss*)
  } > WINDOW :NONE
  /DISCARD/ : { *(.ARM.exidx*) *(.ARM.extab*) }

  ASSERT(signal_init == ORIGIN(WINDOW) + 33, "unexpected descriptor or missing Thumb entry")
  ASSERT((signal_render & 1) == 1, "render entry must be Thumb")
  ASSERT(SIZEOF(.writable) == 0, "module requires writable storage")
}
