# 🦀 hyprlent — Analyse Technique & Pistes d’Amélioration

Ce document détaille l'état actuel du projet (MVP) et propose une roadmap technique pour transformer ce prototype en un gestionnaire de fenêtres robuste, performant et idiomatique en Rust.

---

## 1. Architecture & Concurrence

### 🔄 Intégration du Moteur d’Animation
**Constat :** Le module `animation.rs` (lerp, easing, redirection) est présent et testé, mais inactif. `AppState::apply_layout` applique les positions instantanément via `SetWindowPos`.
**Amélioration :**
- Passer d'un modèle "Push" (mise à jour sur événement) à un modèle "Tick/Frame".
- Introduire un `AnimationEngine` dans `AppState` qui stocke les transitions en cours pour chaque `WindowId`.
- Utiliser un timer haute précision (`timeBeginPeriod(1)` sur Windows) pour rafraîchir les positions à 60 FPS minimum.

### 🧵 Raffinement du Modèle de Threading
**Constat :** `OnceLock<Mutex<AppState>>` centralise tout. Bien que simple, cela peut créer des micro-saccades si les hooks synchrones de Windows attendent le verrou.
**Amélioration :**
- Envisager l'utilisation de `crossbeam-channel` pour découpler la boucle de messages (UI thread) de la logique de calcul (Logic thread).
- Permettre au thread de rendu des overlays d'être indépendant du thread de manipulation des fenêtres cibles.

---

## 2. Qualité du Code & Idiomes Rust

### 🛠️ Décomposition du module `platform`
**Constat :** `win32.rs` (> 30KB) est trop dense. Il mélange énumération, hooks, création de fenêtres et dessin GDI.
**Amélioration :** Scinder en sous-modules :
- `platform/win32/window.rs` : Manipulation brute des HWND.
- `platform/win32/monitor.rs` : Énumération et gestion multi-écrans.
- `platform/win32/hooks.rs` : Logique des hooks clavier et événements système.
- `platform/win32/overlay.rs` : Fenêtres de bordure et bandeaux.

### 🛡️ Type Safety des Handles
**Constat :** Les `HWND` circulent souvent comme des `u64` ou `isize`.
**Amélioration :**
- Créer un wrapper type-safe (ex: `struct SafeHWND(HWND)`) implémente `Send` et `Sync` de manière contrôlée.
- Renforcer la distinction entre un `WindowId` (abstraction core) et un handle système (platform).

### 📝 Logging & Diagnostics
**Constat :** La macro `log!` est rudimentaire.
**Amélioration :** Adopter la crate `tracing`. Cela permet de structurer les logs par "spans" (ex: suivre une fenêtre de sa création à son insertion dans le carrousel) et de filtrer finement la verbosité par module.

---

## 3. Optimisations Performance (Windows)

### 🚀 Batching avec `DeferWindowPos`
**Constat :** Les fenêtres sont déplacées une par une dans une boucle.
**Amélioration :**
- Utiliser l'API Windows `BeginDeferWindowPos` / `DeferWindowPos` / `EndDeferWindowPos`.
- Cela permet d'appliquer tout le layout d'un moniteur de manière atomique, réduisant drastiquement le scintillement (flicker) et les artefacts visuels.

### 🎨 Rendu Moderne (GDI vers Direct2D)
**Constat :** Le rendu des bandeaux utilise GDI (simple mais limité).
**Amélioration :**
- Migrer vers **Direct2D** ou **DirectComposition** pour les overlays.
- Cela permet un rendu accéléré matériellement, une gestion parfaite de l'anti-aliasing pour le texte rotatif et la possibilité d'ajouter des effets visuels (transparence Windows 11, ombres).

---

## 4. Robustesse & OS Intégration

### 📏 Support High-DPI
**Constat :** Absence de gestion explicite du DPI scaling.
**Amélioration :**
- Appeler `SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)` au démarrage.
- Utiliser `GetDpiForWindow` pour ajuster la taille des bandeaux et l'épaisseur des bordures selon l'écran.

### 🧩 Persistence de l'État Utilisateur
**Constat :** Seul le `tile_count` est persisté.
**Amélioration :**
- Sauvegarder automatiquement `win_frac` (la taille préférée par application) dans le fichier TOML.
- Implémenter une "Workspace Persistence" pour restaurer l'ordre du carrousel après un redémarrage.

---

## 📅 Roadmap de Développement Suggérée

1.  **Phase 1 (Refacto) :** Découpage de `win32.rs` et introduction de `tracing`.
2.  **Phase 2 (Animation) :** Activation du moteur d'animation et passage au mode "Tick".
3.  **Phase 3 (Performance) :** Implémentation du batching `DeferWindowPos`.
4.  **Phase 4 (UI) :** Migration vers Direct2D pour des overlays plus esthétiques.
