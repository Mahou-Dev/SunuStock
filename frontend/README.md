# SunuStock — Frontend (Leptos / WASM PWA)

Ce dossier est réservé à l'application frontend **SunuStock** développée avec **Leptos** (compilée en `wasm32-unknown-unknown` via **Trunk**).

Elle consommera directement les contrats typés du crate [`sunustock-shared`](../crates/shared) et fonctionnera en mode **PWA hors-ligne** (Service Worker + IndexedDB), conformément à [ADR-0001](../docs/adr/0001-stack-rust.md) et [ADR-0005](../docs/adr/0005-offline-pwa.md).
