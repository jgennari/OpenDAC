ENTRY(play_render)
MEMORY {
  WINDOW (rx) : ORIGIN = 0x03040000, LENGTH = 32K
}
PHDRS {
  image PT_LOAD FLAGS(5);
}
SECTIONS {
  .play : {
    LONG(0x31594c50)
    LONG(1)
    LONG(screen_id)
    LONG(SIZEOF(.play))
    LONG(play_render - ORIGIN(WINDOW))
    LONG(0x208000 + (screen_id - 1) * LENGTH(WINDOW))
    LONG(ORIGIN(WINDOW))
    LONG(0)
    KEEP(*(.text.play.render))
    *(.text .text.* .rodata .rodata.*)
    . = ALIGN(2);
  } > WINDOW :image
  .writable : {
    *(.data .data.* .bss .bss.* COMMON .got .got.* .sdata* .sbss* .tdata* .tbss*)
  } > WINDOW :NONE
  /DISCARD/ : { *(.ARM.exidx*) *(.ARM.extab*) }
  ASSERT(SIZEOF(.play) <= 10240, "renderer exceeds the 10 KiB staging area")
  ASSERT(play_render == ORIGIN(WINDOW) + 33, "incorrect Thumb entry")
  ASSERT(SIZEOF(.writable) == 0, "renderer requires writable storage")
}
