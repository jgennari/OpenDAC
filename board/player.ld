/* Resident player and the independently loaded Core A extension. */
ENTRY(Reset)
NATIVE_PLAYER = DEFINED(PLAYER_RX_KIB);
MEMORY {
    /* Private runtime code bank. No load segment or other application data. */
    CAL_RX (rx) : ORIGIN = LAYOUT_CAL_RX_BASE, LENGTH = LAYOUT_CATALOG_BASE - LAYOUT_CAL_RX_BASE
    EXTENSION (rx) : ORIGIN = LAYOUT_CORE_A_EXTENSION_BASE, LENGTH = LAYOUT_CORE_A_EXTENSION_BYTES
    STACK (rw) : ORIGIN = LAYOUT_STACK_FLOOR, LENGTH = LAYOUT_STACK_TOP - LAYOUT_STACK_FLOOR
    IMAGE (rx) : ORIGIN = LAYOUT_RX_BASE, LENGTH = LAYOUT_RX_BYTES
}
PHDRS {
    extension PT_LOAD FLAGS(5);
    image PT_LOAD FLAGS(5);
}
SECTIONS {
    .play_store 0 (INFO) : { KEEP(*(.play_store)) } :NONE
    .sig_store 0 (INFO) : { KEEP(*(.sig_store)) } :NONE
    .sig_header 0 (INFO) : { KEEP(*(.sig_header)) } :NONE
    __stack_floor = ORIGIN(STACK);
    /* The first match owns the input section. Leave startup, fault, IRQ,
       USB transport and Loader control in the resident image. */
    .core_a_extension : {
        KEEP(*(.text.companion_entry))
        /* Screen dispatch and loader run only after companion validation. */
        *(.text._ZN6player5media7screens*)
        /* Resident browsing and frame retention, after validated handoff. */
        *(.text._ZN6player5media12render_music*
          .text._ZN6player5media4Slot9retaining*)
        *(.text._ZN7opendac2ui7display* .text._ZN7opendac2ui3peq*)
        *(.text._ZN13opendac_board7library6player5mount*)
        /* Foreground preference restore and save run after extension validation. */
        *(.text._ZN6player5media11preferences11Preferences*
          .text._ZN13opendac_board11preferences17save_with_scratch*)
        *(.text._ZN6player6device3peq*)
        *(.text._ZN7opendac3peq3dsp6design11Preparation*)
        *(.text._ZN6player5media9equalizer7Library7poll_on*
          .text._ZN6player5media9equalizer*11peq_service*
          .text._ZN6player5media9equalizer*14peq_store_step*)
        /* Cold PEQ preset storage and wire format. All callers run after
           companion validation. Keep audio service and storage ownership
           transitions in their existing sections. */
        *(.text._ZN13opendac_board11preferences3peq11checked_lba*
          .text._ZN13opendac_board11preferences3peq13read_manifest*
          .text._ZN13opendac_board11preferences3peq14Store*
          .text._ZN13opendac_board11preferences3peq4read*
          .text._ZN13opendac_board11preferences3peq5write*
          .text._ZN13opendac_board11preferences3peq4wire*)
        __core_a_extension_used_end = ABSOLUTE(.);
        . = ORIGIN(EXTENSION) + LENGTH(EXTENSION);
    } > EXTENSION :extension =0
    .vectors : {
        __vectors = .;
        LONG(ORIGIN(STACK) + LENGTH(STACK))
        LONG(Reset)
        KEEP(*(.exceptions))
    } > IMAGE :image
    ASSERT(SIZEOF(.vectors) == LAYOUT_VECTORS_BYTES && (__vectors & (LAYOUT_VECTORS_BYTES - 1)) == 0, "invalid vector table")
    .companion_checksum ORIGIN(IMAGE) + LAYOUT_COMPANION_CHECKSUM_OFFSET : {
        KEEP(*(.companion_checksum))
    } > IMAGE :image
    ASSERT(SIZEOF(.companion_checksum) == 4
        && __companion_checksum == ADDR(.companion_checksum)
        && ADDR(.companion_checksum) >= ADDR(.vectors) + SIZEOF(.vectors),
        "bad resident companion checksum placement")
    .text : { KEEP(*(.text.startup)) *(.text .text.*) } > IMAGE :image
    .rodata : { *(.rodata .rodata.*) } > IMAGE :image
    .ARM.exidx : { *(.ARM.exidx*) } > IMAGE :image

    /* CAL stages a duplicate of low RX at a fixed delta. Its PC-relative
       calls, literals and tables keep their original layout. No extra load. */
    /* The separately loaded CAL bytes stay in the first companion slot. */
    __cal_rx_source = DEFINED(SPLIT_PLAYER) ? LAYOUT_COMPANION_BASE : ORIGIN(IMAGE);
    __cal_rx_limit = DEFINED(SPLIT_PLAYER) ? __cal_rx_source + __cal_module_bytes
        : ORIGIN(IMAGE) + LENGTH(IMAGE) - LAYOUT_PAGE;
    __cal_rx_base = ORIGIN(CAL_RX);
    __cal_rx_end = __cal_rx_base + (__cal_rx_limit - __cal_rx_source);
    ASSERT(__cal_rx_end <= ORIGIN(CAL_RX) + LENGTH(CAL_RX), "CAL RX copy exceeds HIGHRAM1")
    ASSERT(DEFINED(SPLIT_PLAYER) || (__cal_rx_base - __cal_rx_source) % LAYOUT_PAGE == 0, "CAL RX copy changes alignment")

    /* The startup proof occupies the final page. */
    .high_page ORIGIN(IMAGE) + LENGTH(IMAGE) - LAYOUT_PAGE : {
        KEEP(*(.high_page))
    } > IMAGE :image
    ASSERT(SIZEOF(.high_page) == LAYOUT_PAGE, "missing high page")
    ASSERT(NATIVE_PLAYER == DEFINED(ENGINE_IRQ), "RX profile disagrees with IRQ engine")
    ASSERT(!NATIVE_PLAYER || PLAYER_RX_KIB * 1024 == LENGTH(IMAGE), "bad native RX size")
    ASSERT(ORIGIN(IMAGE) + LENGTH(IMAGE) + LAYOUT_SYSRAM1_GUARD_BYTES <= LAYOUT_SYSRAM1_END, "player RX overlaps SYSRAM1 top guard")
    __scratch = ORIGIN(STACK) + LENGTH(STACK);
    __pcm_blocks = __scratch;
    __pcm_end = __pcm_blocks + 2 * 128 * 8;
    ASSERT((__pcm_blocks & 31) == 0 && __pcm_end <= __scratch + LAYOUT_SCRATCH_BYTES, "bad PCM pool")
    ASSERT(__scratch + LAYOUT_SCRATCH_BYTES <= ORIGIN(IMAGE), "scratch overlaps RX")

    /* The boot proof owns all scratch. The player cache then owns the tail
       up to the diagnostic marker. These symbols allocate no sections. */
    __player_cache_start = __scratch + LAYOUT_SCRATCH_BYTES - LAYOUT_PLAYER_SCRATCH_TAIL_BYTES;
    __player_cache_end = __scratch + LAYOUT_SCRATCH_BYTES - LAYOUT_PLAYER_DIAGNOSTIC_MARKER_BYTES;
    ASSERT(__player_cache_start >= __pcm_end && (__player_cache_start & 31) == 0
        && (__player_cache_end & 31) == 0
        && __player_cache_end - __player_cache_start == LAYOUT_PLAYER_CACHE_BYTES, "bad player cache")

    /* FLAC workspace in SYSRAM0. No loaded or zero-init segment. */
    __flac_frame = LAYOUT_CODEC_BASE;
    __flac_ring = __flac_frame + LAYOUT_CODEC_FRAME_BYTES;
    __flac_fat = __flac_ring + LAYOUT_COMPRESSED_RING_BYTES;
    __flac_end = __flac_fat + LAYOUT_FAT_BYTES;
    ASSERT((__flac_frame & 31) == 0 && __flac_frame >= __scratch + LAYOUT_SCRATCH_BYTES && __flac_end <= ORIGIN(IMAGE), "bad FLAC workspace")

    /* SessionMode grants exclusive ownership of this overlay after checked
       native, audio and storage retirement in the foreground player. */
    __usb_work = __flac_frame;
    ASSERT((__usb_work & 31) == 0 && __usb_work + LAYOUT_USB_BYTES <= __flac_ring, "bad USB workspace")

    /* The IRQ player uses PSP for Thread mode and the vector's MSP for
       exceptions. The existing CAL marker abuts this range from below. */
    __engine_psp_floor = LAYOUT_PROCESS_STACK_FLOOR;
    __engine_psp_top = LAYOUT_PROCESS_STACK_TOP;
    ASSERT(__engine_psp_floor >= __scratch + LAYOUT_SCRATCH_BYTES
        && __engine_psp_top <= __flac_frame
        && __engine_psp_top - __engine_psp_floor == LAYOUT_PROCESS_STACK_BYTES
        && (__engine_psp_top & 7) == 0, "bad IRQ player process stack")

    /* Warm-start breadcrumb and an emergency stack. Nothing loads here. */
    __crash_base = LAYOUT_CRASH_BASE;
    __crash_stack_top = __crash_base + LAYOUT_PAGE;
    ASSERT(__crash_base >= __engine_psp_top
        && __crash_base >= __scratch + LAYOUT_SCRATCH_BYTES
        && __crash_stack_top <= __flac_frame
        && (__crash_base & (LAYOUT_PAGE - 1)) == 0, "bad crash workspace")

    /* Mount catalog in HIGHRAM1. Bounds only; no loaded section. */
    __catalog_start = LAYOUT_CATALOG_BASE;
    __catalog_end = __catalog_start + LAYOUT_CATALOG_BYTES;
    ASSERT(__catalog_start == ORIGIN(CAL_RX) + LENGTH(CAL_RX)
        && (__catalog_start & (LAYOUT_PAGE - 1)) == 0
        && __catalog_end <= LAYOUT_HIGHRAM1_END - LAYOUT_PAGE, "bad catalog bounds")

    /* The foreground owns this Loader RAM after handoff. Bounds only. */
    __foreground_start = LAYOUT_FOREGROUND_START;
    __foreground_end = LAYOUT_FOREGROUND_END;
    ASSERT(((__foreground_start | __foreground_end) & 31) == 0
        && __foreground_start >= LAYOUT_COMPANION_END
        && __foreground_end - __foreground_start == 8 * 1024
        && __foreground_end == ORIGIN(IMAGE), "bad foreground arena bounds")

    /* Bounds only. No linker section or runtime owner. */
    __reserved_ram_start = 0x0300b000;
    __reserved_ram_end = 0x03010000;
    ASSERT(__reserved_ram_end - __reserved_ram_start == 20 * 1024
        && __reserved_ram_start == __crash_stack_top
        && __engine_psp_top <= __crash_base
        && __reserved_ram_end == __flac_frame
        && __reserved_ram_end <= __usb_work, "bad reserved RAM bounds")

    ASSERT(!DEFINED(PLAYER_PROBE_PAGE) || PLAYER_PROBE_PAGE == ADDR(.high_page), "native proof page mismatch")

    .data : { *(.data .data.*) } > STACK :NONE
    .bss (NOLOAD) : { *(.bss .bss.* COMMON) } > STACK :NONE
    ASSERT(SIZEOF(.data) + SIZEOF(.bss) == 0, "mutable statics require startup support")
}
