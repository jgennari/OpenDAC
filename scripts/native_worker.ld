/* Cortex-M3 emulator addresses only. This is not a Nano SRAM assignment. */
ENTRY(echolab_decode_core_reset)
MEMORY {
    IMAGE (rx) : ORIGIN = 0x00000000, LENGTH = 32K
    ARENA (rw) : ORIGIN = 0x20000000, LENGTH = 48K
    STACK (rw) : ORIGIN = 0x2000d000, LENGTH = 8K
}
PHDRS {
    image PT_LOAD FLAGS(5);
    arena PT_LOAD FLAGS(6);
}
SECTIONS {
    .vectors : {
        LONG(__stack_top)
        LONG(echolab_decode_core_reset)
        /* Core exception vectors. External IRQs remain masked. */
        LONG(echolab_decode_core_fault) /* NMI */
        LONG(echolab_decode_core_fault) /* HardFault */
        LONG(echolab_decode_core_fault) /* MemManage */
        LONG(echolab_decode_core_fault) /* BusFault */
        LONG(echolab_decode_core_fault) /* UsageFault */
        LONG(0) LONG(0) LONG(0) LONG(0)
        LONG(echolab_decode_core_fault) /* SVCall */
        LONG(echolab_decode_core_fault) /* DebugMon */
        LONG(0)
        LONG(echolab_decode_core_fault) /* PendSV */
        LONG(echolab_decode_core_fault) /* SysTick */
        . = ORIGIN(IMAGE) + 1024;
        LONG(bench_entry)
        LONG(BENCH_CONFIG)
    } > IMAGE :image
    .text : { *(.text .text.*) } > IMAGE :image
    .rodata : { *(.rodata .rodata.*) } > IMAGE :image
    .ARM.exidx : { *(.ARM.exidx*) } > IMAGE :image
    __image_end = .;

    .bss (NOLOAD) : {
        *(.bss .bss.* COMMON)
    } > ARENA :arena
    .data : { *(.data .data.*) } > ARENA :arena
    ASSERT(SIZEOF(.data) == 0, "worker has unexpected initialized RAM")

    __stack_floor = ORIGIN(STACK);
    __stack_top = ORIGIN(STACK) + LENGTH(STACK);
}
