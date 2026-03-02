
Parfait. On va écrire une **doc d’ingénierie Rust pour hyprlent**, centrée uniquement sur :

* architecture interne
* choix techniques Rust
* interop Windows
* moteur d’animation
* overlay
* roadmap concrète
* squelette de projet Cargo

Je structure ça comme un vrai document technique.

---

# 🦀 hyprlent — Architecture Rust

---

# 1️⃣ Philosophie générale

hyprlent en Rust doit être :

* 🧠 déterministe (le layout vient d’un modèle pur)
* 🧩 modulaire (core indépendant de Win32)
* 🛡️ memory-safe
* 🧵 thread-safe sans locks inutiles
* 🎬 orienté “moteur temps réel léger”

Principe clé :

> Le système Windows est une source d’événements.
> Le modèle interne est la vérité.
> L’engine applique le modèle au système.

---

# 2️⃣ Architecture globale

```
┌────────────────────────────────────┐
│              main                  │
└────────────────────────────────────┘
                │
                ▼
┌────────────────────────────────────┐
│           AppState (global)        │
│  - Screens                         │
│  - Carousels                       │
│  - AnimationEngine                 │
└────────────────────────────────────┘
      ▲                ▲
      │                │
      │                │
┌──────────────┐  ┌──────────────┐
│  Core        │  │  Platform    │
│  (pure)      │  │  (Win32)     │
└──────────────┘  └──────────────┘
```

---

# 3️⃣ Modules Rust recommandés

```
hyprlent/
│
├── Cargo.toml
└── src/
    ├── main.rs
    │
    ├── core/
    │   ├── mod.rs
    │   ├── model.rs
    │   ├── carousel.rs
    │   ├── layout.rs
    │   ├── animation.rs
    │   └── commands.rs
    │
    ├── platform/
    │   ├── mod.rs
    │   ├── windows.rs
    │   ├── hooks.rs
    │   ├── monitors.rs
    │   └── dpi.rs
    │
    ├── renderer/
    │   ├── mod.rs
    │   ├── overlay.rs
    │   └── border.rs
    │
    └── persistence/
        ├── mod.rs
        └── config.rs
```

---

# 4️⃣ Le Core (100% pur Rust)

⚠️ Le core ne connaît PAS Win32.

Il manipule uniquement :

```rust
pub struct WindowId(u64);

pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}
```

---

## 🎠 Carousel

```rust
pub struct Carousel {
    windows: Vec<WindowId>,
    active_index: usize,
}
```

Fonctions clés :

* `next()`
* `prev()`
* `insert_after_active()`
* `remove()`
* `swap_left()`
* `swap_right()`

La logique circulaire est ici.

---

## 🧮 Layout Engine

Responsable de :

```
fn compute_layout(
    carousel: &Carousel,
    screen_rect: Rect,
    mode: DisplayMode,
) -> Vec<(WindowId, Rect)>
```

Il retourne une liste déterministe de positions.

Aucune API Windows ici.

---

## 🎬 Animation Engine

Chaque fenêtre animée :

```rust
pub struct Animation {
    start: Rect,
    target: Rect,
    start_time: Instant,
    duration: Duration,
}
```

Tick :

```rust
fn update(&mut self, now: Instant) -> Rect
```

Easing recommandé :

```rust
fn ease_in_out(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}
```

---

# 5️⃣ Platform Layer (Win32)

Crate principal :

```toml
windows = { version = "0.54", features = [
    "Win32_Foundation",
    "Win32_UI_WindowsAndMessaging",
    "Win32_Graphics_Dwm",
    "Win32_System_Threading"
]}
```

---

## 🎯 Responsabilités

* Enumérer les fenêtres
* Appliquer SetWindowPos
* Lire focus
* Hook création/destruction
* Gérer multi-moniteurs

---

## 🪟 Exemple minimal

Énumérer les fenêtres :

```rust
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowTextW, IsWindowVisible,
};
```

---

## Hooks

Utiliser :

```
SetWinEventHook(
    EVENT_OBJECT_CREATE,
    EVENT_OBJECT_DESTROY,
    ...
)
```

Thread dédié recommandé.

---

# 6️⃣ Renderer (Overlay)

Option recommandée : fenêtre Win32 :

* WS_EX_TOPMOST
* WS_EX_LAYERED
* WS_EX_TRANSPARENT
* borderless
* click-through partiel

But :

* dessiner les bandeaux
* dessiner bordure active

Pour le rendu :

* GDI suffit au début
* Direct2D plus tard

---

# 7️⃣ Concurrency Model

Architecture simple et propre :

```
Thread 1 : Event loop Windows
Thread 2 : Core + Animation tick (60fps)
Thread 3 : Hook callbacks
```

Communication via :

```rust
crossbeam::channel
```

Pas besoin de mutex lourds si tu centralises l’état.

---

# 8️⃣ Persistance

Crates :

```toml
serde = { version = "1", features = ["derive"] }
serde_json = "1"
directories = "5"
```

Config exemple :

```rust
pub struct AppConfig {
    pub tiles_per_screen: HashMap<String, usize>,
    pub app_sizes: HashMap<String, f32>,
}
```

---

# 9️⃣ Roadmap réaliste

---

## 🟢 Phase 1 — Base Win32

Objectif :

* Lister fenêtres visibles
* Les déplacer manuellement

Pas de carrousel.

---

## 🟢 Phase 2 — Core isolé

Implémenter :

* Carousel
* Layout engine
* Tests unitaires

100% pur Rust.

---

## 🟢 Phase 3 — Intégration

Connecter :

* Core → Win32
* SetWindowPos via layout

Pas encore d’animation.

---

## 🟢 Phase 4 — Animation Engine

* Interpolation
* Tick 60fps
* Interruption propre

---

## 🟢 Phase 5 — Hooks automatiques

* Détection nouvelles fenêtres
* Insertion après active
* Gestion fermeture

---

## 🟢 Phase 6 — Overlay bandeaux

* Fenêtre transparente
* Dessin titres verticaux
* Click = focus

---

## 🟢 Phase 7 — Multi-écran complet

* MonitorFromWindow
* Carrousel par écran
* Focus inter-écran

---

# 🔟 Estimation réaliste

Si tu bosses régulièrement :

* MVP minimal : 3–4 semaines
* Version stable propre : 2–3 mois

---

# 🎯 Pourquoi Rust est un très bon choix ici

Parce que :

* Beaucoup d’état mutable complexe
* Logique pure testable
* Concurrency maîtrisée
* Sécurité mémoire critique (interop système)

C’est exactement un projet “Rust parfait”.

---

Si tu veux, prochaine étape possible :

* 🔥 Je te génère un `Cargo.toml` + skeleton initial prêt à compiler
* 🎠 On design le Carousel en profondeur (avec edge cases)
* 🧵 On définit précisément le modèle multi-thread
* 🖥️ On écrit le premier exemple Win32 minimal

Tu veux commencer par quoi concrètement ?
