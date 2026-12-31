/* Loader delivery and source aliases allocate no player ELF sections. */
__cal_module_load = __catalog_start;
ASSERT(__cal_module_load == 0x03024000 && __cal_rx_source == 0x03044000
    && __cal_module_bytes >= 8 && (__cal_module_bytes & 3) == 0
    && __cal_module_bytes <= __catalog_end - __cal_module_load
    && __cal_module_bytes <= ORIGIN(IMAGE) - __cal_rx_source, "bad separate CAL module bounds")

cal_payload_worker_entry = __cal_rx_source + __cal_worker_offset;
opendac_decode_core_reset = __cal_rx_source + __cal_reset_offset;
opendac_decode_core_fault = __cal_rx_source + __cal_fault_offset;
opendac_decode_core_fault_park = __cal_rx_source + __cal_park_offset;
ASSERT((__cal_worker_offset & 1) && __cal_worker_offset < __cal_module_bytes
    && (__cal_reset_offset & 1) && __cal_reset_offset < __cal_module_bytes
    && (__cal_fault_offset & 1) && __cal_fault_offset < __cal_module_bytes
    && (__cal_park_offset & 1) && __cal_park_offset < __cal_module_bytes, "bad CAL Thumb offsets")
