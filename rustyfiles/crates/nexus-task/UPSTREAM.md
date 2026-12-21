# Nexus Task Manager

Vendored from [HyperTask v0.3.0](https://github.com/gelenmedya/hypertask/tree/132f2998d88537fc5754169a86d9a8cfc5825ecd), commit `132f2998d88537fc5754169a86d9a8cfc5825ecd`, MIT (see LICENSE).

The full Rust source and interface locales are retained in this tree; the compiled add-on is not needed. Nexus uses the local rf-startup/rf-glass crates and the parent workspace's GPUI patch. It links this crate as a library and routes the task manager and its elevation helpers through Nexus.exe. The original standalone installer, CI and documentation are not needed to build the integrated role. The app logo's raw pixels are retained as a fallback; Nexus owns the Windows executable icon and metadata. The four Inal Sans font binaries are shared with the existing rf-app assets rather than duplicated in this crate.

The standalone global shortcut and IFEO Task Manager replacement are not enabled in the portable build. Normal process/service management and explicit administrator restart remain available.

This source integration needs Windows compilation and smoke testing.
