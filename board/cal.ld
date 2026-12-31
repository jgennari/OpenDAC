/* Separate decoder, linked for its final execution address in HIGHRAM1. */
ENTRY(worker_entry)
EXTERN(opendac_decode_core_reset opendac_decode_core_fault opendac_decode_core_fault_park)
MEMORY {
    CAL_RX (rx) : ORIGIN = LAYOUT_CAL_RX_BASE, LENGTH = LAYOUT_CATALOG_BASE - LAYOUT_CAL_RX_BASE
}
PHDRS {
    image PT_LOAD FLAGS(5);
}
SECTIONS {
    .text : { *(.text .text.*) } > CAL_RX :image
    .rodata : { *(.rodata .rodata.*) } > CAL_RX :image
    .ARM.exidx : { *(.ARM.exidx*) } > CAL_RX :image

    __cal_rx_base = ORIGIN(CAL_RX);
    __cal_rx_end = ABSOLUTE(.);
    ASSERT(ADDR(.text) == __cal_rx_base && (__cal_rx_end & 3) == 0
        && __cal_rx_end <= ORIGIN(CAL_RX) + LENGTH(CAL_RX), "bad CAL RX bounds")

    .data : { *(.data .data.* .sdata .sdata.* .got .got.* .tdata .tdata.*) } > CAL_RX :NONE
    .bss (NOLOAD) : { *(.bss .bss.* .sbss .sbss.* .tbss .tbss.* COMMON) } > CAL_RX :NONE
    ASSERT(SIZEOF(.data) + SIZEOF(.bss) == 0, "CAL requires no mutable statics")
}
