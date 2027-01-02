/* Loader delivery and source aliases allocate no player ELF sections. */
__cal_module_load = LAYOUT_COMPANION_BASE;
__companion_end = LAYOUT_COMPANION_END;
ASSERT(__cal_module_load == __cal_rx_source
    && __cal_module_bytes >= 8 && (__cal_module_bytes & 3) == 0
    && __cal_module_bytes <= LAYOUT_CAL_RX_BYTES
    && __cal_rx_limit <= LAYOUT_CORE_A_EXTENSION_BASE
    && __flac_end + LAYOUT_PAGE <= __cal_module_load
    && ADDR(.core_a_extension) + SIZEOF(.core_a_extension) == __companion_end
    && __companion_end <= __foreground_start, "bad companion bounds")

cal_payload_worker_entry = __cal_rx_source + __cal_worker_offset;
opendac_decode_core_reset = __cal_rx_source + __cal_reset_offset;
opendac_decode_core_fault = __cal_rx_source + __cal_fault_offset;
opendac_decode_core_fault_park = __cal_rx_source + __cal_park_offset;
ASSERT((__cal_worker_offset & 1) && __cal_worker_offset < __cal_module_bytes
    && (__cal_reset_offset & 1) && __cal_reset_offset < __cal_module_bytes
    && (__cal_fault_offset & 1) && __cal_fault_offset < __cal_module_bytes
    && (__cal_park_offset & 1) && __cal_park_offset < __cal_module_bytes, "bad CAL Thumb offsets")
