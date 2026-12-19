# Mac desktop adapter

DataStudio uses the desktop exports, action macro and window helper from
[Longbridge GPUI Kit 0.12.0](https://github.com/longbridge/gpui-kit/tree/7fa360ad951364126c9d76b4842e2765b054c19f/crates/kit).
The upstream crate checksum in Cargo.lock is
`6384e5a98e163677bffbcc4f31dd6de304ea3ec7732d7d605c85dd937992c33f`.
The [Apache 2.0 license](LICENSE-APACHE) ships in the Mac bundle.

The published manifest enables `runtime_shaders` on the platform crate.
Cargo features are additive. This smaller manifest selects the same pinned
GPUI Pre engine, component, SQL grammar, font and asset crates without
that feature. The Apple renderer then builds and embeds its own Metal
library with Xcode. The adapter omits the unused platforms, alternate
engine and test exports. The other platforms still use the original Kit.

When upgrading, compare the macro, initialization and window helper with
the new upstream version. Check `cargo tree -e features -i gpui-pre-apple`
on Mac for accidental `runtime_shaders` activation. Remove this adapter
when Kit offers the build-time option directly.

## Mac window memory

During window creation, DataStudio borrows GPUI’s AppKit view on the
main thread. When its backing layer is a CAMetalLayer, it limits the
drawable pool to two before the first draw. Other layers keep their
existing settings. No view or raw pointer is stored. Keep the typed
layer check when upgrading the renderer. The direct AppKit, Quartz Core
and raw-window-handle dependencies reuse the versions in Cargo.lock.
Check frame pacing on the same display with both Mac UI benchmarks.
