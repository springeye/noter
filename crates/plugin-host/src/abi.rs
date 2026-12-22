//! Noter plugin ABI v1 constants.
//!
//! See the crate-level documentation in `lib.rs` for the full contract.

/// Import module name guests use to reach the host.
pub const ABI_IMPORT_MODULE: &str = "noter:host";

/// Import function name (plugin -> host). Signature:
/// `(req_ptr: i32, req_len: i32) -> resp_ptr: i32`.
pub const ABI_IMPORT_FUNC: &str = "host_call";

/// Export function name (host -> plugin). Signature:
/// `(req_ptr: i32, req_len: i32) -> resp_ptr: i32`.
pub const ABI_EXPORT_FUNC: &str = "host_call";

/// Required linear memory export name.
pub const ABI_MEMORY_EXPORT: &str = "memory";

/// Optional exported global carrying the plugin API version the guest
/// was built against. Type `i32`. When absent, the host assumes
/// version 1 (the current API version).
pub const ABI_VERSION_GLOBAL: &str = "plugin_api_version";

/// Request scratch area inside guest memory: `[0, 65536)`.
/// The host writes the request JSON here before calling the export.
pub const ABI_REQ_ADDR: u32 = 0;
pub const ABI_REQ_AREA: u32 = 65_536;

/// Guest reply scratch area: `[131072, 196608)`. Layout at `resp_ptr`:
/// `[4-byte LE length][JSON bytes]`.
pub const ABI_RESP_ADDR: u32 = 131_072;
pub const ABI_RESP_AREA: u32 = 65_536;

/// Host import reply scratch area: `[196608, 262144)`. The import
/// handler writes its reply here and returns this address.
pub const ABI_HOST_RESP_ADDR: u32 = 196_608;
pub const ABI_HOST_RESP_AREA: u32 = 65_536;

/// Minimum linear memory a plugin must export: the highest scratch
/// area end, rounded up to WASM pages (4 pages = 256 KiB).
pub const ABI_MIN_MEMORY_BYTES: usize = (ABI_HOST_RESP_ADDR + ABI_HOST_RESP_AREA) as usize;

/// Maximum payload length for any single envelope (both directions).
pub const ABI_MAX_PAYLOAD: usize = 65_536;
