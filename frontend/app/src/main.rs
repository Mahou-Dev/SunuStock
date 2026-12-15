//! Binaire principal `sunustock-app` (cible WebAssembly `wasm32-unknown-unknown`).

fn main() {
    sunustock_app::mount_app();
}
