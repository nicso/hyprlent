# hyprlent — spécification fonctionnelle

> Document de référence pour le portage de l'application vers n'importe quel
> langage ou environnement.  Il décrit les structures de données, les
> algorithmes et les interactions avec l'OS, sans s'appuyer sur des
> constructions propres à AutoHotkey.

---

## 1. Vue d'ensemble

**hyprlent** est un gestionnaire de fenêtres superposé (*overlay*) pour
Windows, inspiré du compositeur Wayland **niri**.  Il ne remplace pas le
gestionnaire de fenêtres natif : il se greffe par-dessus via des API Win32 et
repositionne les fenêtres existantes selon ses propres règles.

Comportement fondamental :
- Les fenêtres de chaque monitor sont rangées dans un **strip** ordonné de
  gauche à droite.
- La fenêtre active occupe la majorité de l'espace ; les autres sont soit des
  **bandeaux** (barres latérales de 40 px avec titre en rotation), soit des
  **tiles** côte-à-côte.
- Toutes les transitions de position sont animées (easing cubique, ~120 ms).

---

## 2. Modèle de données (état global)

### 2.1 Structures principales

| Nom | Type | Contenu |
|-----|------|---------|
| `workspaces` | `Map<MonitorHandle, List<WindowHandle>>` | Strip ordonné de chaque monitor. |
| `windowMonitor` | `Map<WindowHandle, MonitorHandle>` | Appartenance d'une fenêtre à un monitor. |
| `windowWidth` | `Map<WindowHandle, float>` | Fraction de largeur assignée (1/3, 1/2, 2/3, 1.0). |
| `windowSizes` | `Map<string, float>` | Taille par défaut par nom d'exécutable (persistée). |
| `monitorFocus` | `Map<MonitorHandle, WindowHandle>` | Dernière fenêtre active par monitor. |
| `viewportStart` | `Map<MonitorHandle, WindowHandle>` | Ancre gauche du viewport en mode split. |
| `tileCounts` | `Map<MonitorHandle, int>` | Nombre maximal de tiles visibles par monitor. |

### 2.2 Bandeaux

| Nom | Type | Contenu |
|-----|------|---------|
| `bandeaux` | `Map<WindowHandle, GUIObject>` | Fenêtre overlay pour chaque bandeau. |
| `bandeauTitles` | `Map<WindowHandle, string>` | Dernier titre rendu (clé de cache). |
| `bandeauLastRender` | `Map<WindowHandle, timestamp>` | Horodatage du dernier rendu bitmap (debounce). |
| `bitmaps` | `Map<WindowHandle, BitmapHandle>` | Bitmap GDI actif pour chaque bandeau. |
| `offscreen` | `Map<WindowHandle, bool>` | Vrai si la fenêtre réelle a été déplacée à x = −32768. |

### 2.3 Animation

| Nom | Type | Contenu |
|-----|------|---------|
| `anims` | `Map<WindowHandle, AnimState>` | Animation en cours par fenêtre. |

`AnimState` :
```
{ x1, y1, w1, h1,   // position de départ
  x2, y2, w2, h2,   // position cible
  t0,               // timestamp de début (ms)
  dur }             // durée totale (ms)
```

### 2.4 Constantes configurables

| Constante | Défaut | Rôle |
|-----------|--------|------|
| `BANDEAU_W` | 40 px | Largeur d'un bandeau. |
| `BANDEAU_GAP` | 0 px | Espace entre bandeaux et fenêtre active. |
| `TILE_COUNT_DEFAULT` | 3 | Nombre de tiles visibles en mode split (fallback). |
| `SPLIT_FRAC_DEFAULT` | 0.60 | Fraction occupée par la fenêtre focalisée en split. |
| `ANIM_DUR` | 120 ms | Durée de l'animation de déplacement. |
| `BORDER_ACTIVE` | `0x00FFCC33` | Couleur de bordure DWM (format BGR Win32). |

---

## 3. Cycle de vie d'une fenêtre

### 3.1 Filtrage — `IsValidTarget(hwnd)`

Une fenêtre est éligible si elle satisfait **toutes** ces conditions :
1. N'est pas minimisée.
2. Possède le style `WS_VISIBLE`.
3. Ne possède pas le style `WS_CHILD`.
4. N'est pas une *tool window* (`WS_EX_TOOLWINDOW`) sauf si elle porte aussi
   `WS_EX_APPWINDOW`.
5. A un titre non vide.
6. Sa classe Win32 n'est pas dans la liste d'exclusion
   (`Progman`, `WorkerW`, `Shell_TrayWnd`, `Shell_SecondaryTrayWnd`,
   `XamlExplorerHostIslandWindow`).
7. Son nom d'exécutable n'est pas dans la liste `EXCLUDED_EXES`.

### 3.2 Découverte initiale — `InitWorkspaces()`

Au démarrage :
1. Énumérer toutes les fenêtres avec `WinGetList` (ou équivalent).
2. Pour chaque fenêtre valide : récupérer sa position, calculer son centre X,
   la rattacher à son monitor.
3. Trier les fenêtres de chaque monitor par centre X croissant.
4. Peupler `workspaces` et `windowMonitor`.
5. Appliquer `RepositionStrip` sur chaque monitor autour de la fenêtre active
   (ou de la première fenêtre si aucune n'est active).

### 3.3 Découverte réactive — `OnWindowForeground(hwnd)`

Déclenché par `EVENT_SYSTEM_FOREGROUND` (et `EVENT_SYSTEM_MINIMIZEEND`) :
1. Si `hwnd` est déjà dans `windowMonitor` : passer à l'étape 5.
2. Appeler `IsValidTarget(hwnd)`.
   - Si invalide **et** titre vide : programmer un retry à +500 ms
     (`RetryForeground`).
   - Si invalide pour toute autre raison : ignorer.
3. Déterminer le monitor de `hwnd`.
4. Insérer `hwnd` dans le strip **après** la dernière fenêtre focalisée sur ce
   monitor (selon `monitorFocus`), ou en fin de strip si aucune.
   - Appliquer la taille sauvegardée depuis `windowSizes[exe]` si disponible.
5. Mettre à jour `monitorFocus[monitor] = hwnd`.

**Retry** (`RetryForeground`) : si la fenêtre est toujours au premier plan et
n'est pas encore suivie, rappeler `OnWindowForeground`, puis `RepositionStrip`
si elle est toujours active.

### 3.4 Suppression — `OnWindowDestroyed(hwnd)`

Déclenché par `EVENT_OBJECT_DESTROY` et `EVENT_SYSTEM_MINIMIZESTART` :
1. Si `hwnd` n'est pas dans `windowMonitor` : ignorer.
2. Retenir `hMon = windowMonitor[hwnd]`, supprimer les entrées dans
   `windowMonitor`, `windowWidth`, détruire le bandeau.
3. Retirer `hwnd` du strip `workspaces[hMon]`, noter son ancien index.
4. Si le strip est vide : fin.
5. Choisir le `focusIdx` : l'ancien index clamped à la nouvelle longueur ;
   si la fenêtre actuellement au premier plan appartient au même monitor, la
   préférer.
6. Appeler `RepositionStrip`.

### 3.5 Changement de monitor — `OnWindowMoved(hwnd)`

Déclenché par `EVENT_SYSTEM_MOVESIZEEND` (fin de drag) :
1. Comparer l'ancien monitor (`windowMonitor[hwnd]`) au monitor actuel
   (recalculé par position).
2. Si identique : ignorer.
3. Retirer `hwnd` de l'ancien strip, l'ajouter en fin du nouveau strip.
4. Mettre à jour `windowMonitor[hwnd]`.
5. Appeler `RepositionStrip` sur l'ancien et le nouveau monitor.

---

## 4. Moteur de layout — `RepositionStrip`

Signature : `RepositionStrip(strip, focusedIndex, monitor, left, top, width, height)`

`step = BANDEAU_W + BANDEAU_GAP`

### 4.1 Cas trivial (1 fenêtre)

La seule fenêtre prend toute la surface du monitor.

### 4.2 Mode bandeau (`focusFrac >= 1.0`)

Utilisé quand la fenêtre active n'a pas de fraction assignée (ou `1.0`).

```
nLeft  = focusedIndex - 1          // fenêtres à gauche
nRight = n - focusedIndex          // fenêtres à droite
focusX = left + nLeft * step
focusW = width - (nLeft + nRight) * step

Fenêtre active  → AnimStart(focusX, top, focusW, height)
Bandeaux gauche → positions [left, left+step, ..., focusX - step]
Bandeaux droite → positions [focusX + focusW + gap, ...]
```

Chaque bandeau alterne entre deux couleurs de fond selon sa parité.

### 4.3 Mode split (`focusFrac < 1.0`)

Jusqu'à `nVisible = min(n, tileCounts[monitor] ?? TILE_COUNT_DEFAULT)` fenêtres
sont affichées côte à côte. Les autres sont en bandeaux sur les bords.

**Calcul du viewport** (sticky — ne glisse que si la fenêtre active en sort) :

```
1. Restaurer tileL depuis viewportStart[monitor] (si l'ancre existe encore).
2. Sinon : tileL = max(1, focusedIndex - (nVisible-1)//2)
3. Clamper : tileL ∈ [1, n - nVisible + 1]
4. tileR = tileL + nVisible - 1
5. Si focusedIndex < tileL : tileL = focusedIndex
   Si focusedIndex > tileR : tileL = focusedIndex - nVisible + 1
6. Re-clamper tileL/tileR.
7. Persister : viewportStart[monitor] = strip[tileL]
```

**Répartition des largeurs** :

```
nBLeft   = tileL - 1             // bandeaux à gauche
nBRight  = n - tileR             // bandeaux à droite
tileAreaX = left + nBLeft * step
tileAreaW = width - (nBLeft + nBRight) * step

focusW = round(focusFrac * tileAreaW)
focusW = clamp(focusW, 1, tileAreaW - (nTiles - 1))
otherW = (tileAreaW - focusW) // (nTiles - 1)   // 0 si nTiles = 1
```

Le dernier tile absorbe les pixels résiduels dus aux arrondis.

Les tiles sont positionnés par `SetWindowPos` synchrone (pas d'animation) ;
les bandeaux par `ShowBandeau`.

---

## 5. Bandeaux

Un bandeau est une fenêtre overlay transparente aux événements, positionnée
exactement sur la tranche latérale qu'occuperait la fenêtre réelle.  La fenêtre
réelle est simultanément déplacée à `x = −32768` (hors écran).

### 5.1 Rendu — `ShowBandeau(hwnd, x, monTop, monH, bgColor)`

1. Si la fenêtre réelle n'est pas encore hors écran : la déplacer à `(x−32768, monTop)`.
2. Si un overlay existe déjà pour `hwnd` :
   - Le repositionner immédiatement (`SetWindowPos`).
   - Si le titre a changé **et** que le dernier rendu date de plus de 250 ms :
     régénérer le bitmap, l'affecter au contrôle image, mettre à jour le cache.
3. Sinon (première fois) :
   - Créer une fenêtre overlay (`AlwaysOnTop`, sans bordure, sans ombre DWM).
   - Ajouter un contrôle image plein format.
   - Générer le bitmap initial.
   - Appliquer une région de clip exacte pour éviter le débordement DWM.
   - Placer la fenêtre sous la taskbar dans l'ordre Z.
   - Connecter le clic à `BandeauActivate(hwnd)`.

### 5.2 Bitmap — `BandeauBitmap(primary, secondary, w, h, bgColor, textColor)`

Rendu GDI pur :
- Fond uni.
- Deux traits verticaux de 1 px sur les bords gauche et droit (couleur sombre).
- Titre découpé : `primary` = partie après le dernier ` - ` (nom de l'app) ;
  `secondary` = partie avant (nom du document).
- Texte affiché en rotation 90° (de bas en haut) via `lfEscapement = 900`.
  Nécessite le mode graphique `GM_ADVANCED`.
- `primary` en gras à 16 px, centré verticalement à `h/2`.
- `secondary` en normal à 12 px, à `h/4`.

### 5.3 Destruction — `HideBandeau(hwnd)`

- Détruire l'overlay.
- Libérer le bitmap GDI.
- Supprimer toutes les entrées de cache.
- Effacer l'entrée `offscreen[hwnd]` (la fenêtre réelle pourra être repositionnée).

### 5.4 Activation au clic — `BandeauActivate(hwnd)`

Équivalent à `FocusDirection` : active `hwnd` et repositionne le strip autour
de lui.

---

## 6. Moteur d'animation

### 6.1 Démarrage — `AnimStart(hwnd, x2, y2, w2, h2)`

- Si une animation est déjà en cours pour `hwnd` : calculer la position
  interpolée courante et l'utiliser comme point de départ (pas de saut visible).
- Si la fenêtre est hors écran (x < −1000) : appliquer la cible immédiatement
  sans animation.
- Stocker `AnimState` dans `anims[hwnd]` et activer le timer `AnimTick` à 16 ms.

### 6.2 Tick — `AnimTick()` (toutes les 16 ms ~60 fps)

Pour chaque animation en cours :
```
t = (now - t0) / dur            // ∈ [0, 1]
e = ease(t)                     // cubique symétrique
pos = start + (target - start) * e
SetWindowPos(pos)               // NOZORDER | NOACTIVATE | ASYNCWINDOWPOS
```

Quand `t >= 1` : appliquer la cible exacte et supprimer l'entrée.
Quand toutes les animations sont terminées : désactiver le timer.

### 6.3 Fonction d'easing

```
ease(t) = 4t³               si t < 0.5
ease(t) = 1 - (-2t+2)³ / 2  sinon
```

---

## 7. Gestion multi-monitor

### 7.1 Identification des monitors

Chaque monitor est identifié par son handle opaque (`HMONITOR`).  Pour la
persistance (config), on utilise une **clé stable** : `"left,top"` du work area
(zone de travail hors taskbar).

### 7.2 Navigation entre monitors — `FocusMonitor(dir)`

1. Construire la liste des monitors ayant des fenêtres, triée par position
   (X pour gauche/droite, Y pour haut/bas).
2. Trouver l'index du monitor actuel.
3. Calculer l'index cible (avec wrap).
4. Activer la dernière fenêtre focalisée sur le monitor cible
   (depuis `monitorFocus`) ou la première du strip.
5. **Déplacer le curseur souris** au centre du work area cible — nécessaire pour
   que Windows ouvre les nouvelles applications sur le bon écran.
6. Appeler `RepositionStrip`.

### 7.3 Envoi d'une fenêtre vers un monitor — `MoveWindowToMonitor(dir)`

1. Même tri de monitors que `FocusMonitor`.
2. Retirer `hwnd` du strip source, l'ajouter en fin du strip cible.
3. Repositionner les deux monitors.
4. Maintenir le focus sur `hwnd`.

---

## 8. Commandes utilisateur

### 8.1 Navigation dans le strip — `FocusDirection(dir)`

- Calculer `targetIdx = currentIdx ± 1`.
- **Wrap** : si < 1 → dernier ; si > n → premier.
- Guard d'urgence : si la fenêtre active n'est pas encore dans `windowMonitor`
  (hook pas encore déclenché), l'y ajouter immédiatement.
- Activer la fenêtre cible, appeler `RepositionStrip`.

### 8.2 Redimensionnement — `ResizeWindow(dir)`

Cycle de fractions : `[1/3, 1/2, 2/3, 1.0]`.

- `grow` : avancer d'un cran dans le cycle.
- `shrink` : reculer d'un cran.  Si déjà au minimum : minimiser la fenêtre,
  la retirer du strip, activer la voisine.

Après changement :
- Mettre à jour `windowWidth[hwnd]`.
- Persister dans `windowSizes[exe]` et sauvegarder la config.
- Appeler `RepositionStrip`.

### 8.3 Réorganisation — `SwapWindow(dir)`

Échanger `hwnd` avec son voisin dans le strip (pas de wrap).
Repositionner autour de la nouvelle position de `hwnd`.

### 8.4 Nombre de tiles — `SetTileCount(n)`

- Stocker `tileCounts[curMon] = n`.
- Réinitialiser `viewportStart[curMon]` (forcer le recentrage).
- Appeler `RepositionStrip`.
- Sauvegarder la config.

### 8.5 Fermeture de fenêtre

Envoyer `Alt+F4` à la fenêtre active (après avoir relâché les modificateurs).

---

## 9. Bordure de fenêtre active (DWM)

À chaque changement de fenêtre au premier plan :
- Retirer la couleur de bordure de l'ancienne fenêtre (restaurer la valeur
  système par défaut : `0xFFFFFFFF`).
- Appliquer `BORDER_ACTIVE` à la nouvelle via `DwmSetWindowAttribute`
  (`DWMWA_BORDER_COLOR = 34`).

Un timer à 100 ms réapplique la couleur sur la fenêtre active, nécessaire pour
les apps Electron/Chrome qui réinitialisent les attributs DWM.

Format de couleur : `0x00BBGGRR` (BGR, octet de poids fort = 0).

---

## 10. Persistance — `hyprlent.toml`

Fichier créé au premier démarrage dans le répertoire du script.

### Structure

```toml
[config]
tile_count_default = 3
bandeau_width = 40
anim_duration = 120
border_color_active = "00FFCC33"   # format BGR Win32, 8 hex
split_frac_default = 0.60
excluded_exes = []
excluded_classes = ["Progman", "WorkerW", "Shell_TrayWnd",
                    "Shell_SecondaryTrayWnd", "XamlExplorerHostIslandWindow"]

[tile_counts]
"0,0" = 3       # clé = "left,top" du work area du monitor
"1920,0" = 2

[window_sizes]
chrome.exe = 0.50
code.exe = 0.67
```

### Chargement en deux passes

1. **Avant `InitWorkspaces`** : lire `[config]` et `[window_sizes]` pour
   initialiser les constantes et `windowSizes`.
2. **Après `InitWorkspaces`** : lire `[tile_counts]` (les handles de monitor
   sont disponibles à ce stade seulement).

### Sauvegarde

Appelée après `SetTileCount` et `ResizeWindow`.  Écrit l'état complet.

---

## 11. Hooks système (Win32 WinEvent)

| Événement | Valeur | Handler |
|-----------|--------|---------|
| `EVENT_SYSTEM_FOREGROUND` | `0x0003` | `OnWindowForeground` |
| `EVENT_OBJECT_DESTROY` | `0x8001` | `OnWindowDestroyed` (si `idObject = 0`) |
| `EVENT_SYSTEM_MINIMIZESTART` | `0x0016` | `OnWindowDestroyed` |
| `EVENT_SYSTEM_MINIMIZEEND` | `0x0017` | `OnWindowForeground` |
| `EVENT_SYSTEM_MOVESIZEEND` | `0x000B` | `OnWindowMoved` |

Tous les hooks sont enregistrés avec `WINEVENT_SKIPOWNPROCESS`.

---

## 12. Détails d'implémentation Win32

| Opération | API |
|-----------|-----|
| Déplacer une fenêtre | `SetWindowPos` avec `NOZORDER\|NOACTIVATE\|ASYNCWINDOWPOS` pour le moteur d'animation ; synchrone (sans `ASYNCWINDOWPOS`) pour les tiles en mode split. |
| Restaurer une fenêtre maximisée | Avant tout `SetWindowPos`, vérifier et restaurer si maximisée. |
| Identifier le monitor d'une fenêtre | `MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST)` |
| Work area d'un monitor | `GetMonitorInfo` → champ `rcWork` (offset 20 dans la structure). |
| Fenêtre au point | `WindowFromPoint` + `GetAncestor(GA_ROOT)` pour remonter à la fenêtre racine. |
| Déplacer le curseur | `SetCursorPos` |
| Résolution timer | `timeBeginPeriod(1)` au démarrage pour des animations fluides à 60 fps. |
| Clipping DWM | `SetWindowRgn` sur les overlays bandeaux pour éviter le débordement de la bordure DWM au-delà des limites déclarées. |
| Désactiver ombre DWM | `DwmSetWindowAttribute(hwnd, DWMWA_NCRENDERING_POLICY, 2)` sur les overlays. |
