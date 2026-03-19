# Viewport — comportement attendu

## Structure

- Le carousel contient `n` fenêtres dans un ordre circulaire fixe.
- Le viewport affiche `tc` fenêtres consécutives (`tc` choisi par l'utilisateur via Win+Shift+[1-4]).
- Les `n - tc` autres fenêtres sont en strip (hors viewport).
- Une fenêtre du viewport est "active" (a le focus). Sa taille peut différer des autres selon la configuration.
- Le tout est circulaire : la dernière fenêtre est adjacente à la première.

## Navigation (NAV_NEXT / NAV_PREV)

**NAV_NEXT (→)**

- Si l'active n'est **pas** la fenêtre la plus à droite du viewport :
  → déplacer le focus d'un cran à droite. Le viewport ne bouge pas.
- Si l'active **est** la fenêtre la plus à droite :
  → le viewport avance de 1 : la fenêtre la plus à gauche sort en strip, une nouvelle fenêtre entre à droite. Le focus suit sur cette nouvelle fenêtre.

**NAV_PREV (←)**

Symétrique exact de NAV_NEXT.

## Changement de focus externe (clic, alt+tab, etc.)

- Le viewport reste fixe.
- La fenêtre focusée reste à sa position dans le viewport.
- Sa taille peut changer (prendre la fraction "active") selon la configuration utilisateur.

## Exemple avec tc=2, n=4 — [A, B, C, D]

```
État initial :   [A, B] C D    (A tile gauche, B active droite)

NAV_NEXT →       [A, B] C D    (A active gauche, B... non)
```

Correction — l'active est B (droite) dès le départ :

```
[A, B] C D    focus=B (droite)
NAV_NEXT →  A [B, C] D    viewport +1, focus=C
NAV_NEXT →  A  B [C, D]   viewport +1, focus=D
NAV_NEXT →  D  A [B, C]   viewport +1 (wrap), focus=...
```

Formulation correcte avec la notation `[tile, ACTIVE]` :

```
[A, B] C D  →  A [B, C] D  →  A B [C, D]  →  B C [D, A]  →  C D [A, B]  →  ...
```

Cas focus interne (focus=B, NAV_NEXT, B n'est pas au bord droit) :

```
[A, B, C] D  (focus=A, gauche)
NAV_NEXT →  [A, B, C] D  (focus=B, milieu)  — viewport fixe
NAV_NEXT →  [A, B, C] D  (focus=C, droite)  — viewport fixe
NAV_NEXT →   A [B, C, D]  (focus=D)          — viewport +1
```

## Invariants

1. L'active est toujours dans le viewport.
2. NAV déplace le viewport d'exactement **±1** quand l'active atteint un bord — jamais plus.
3. Un focus externe ne déplace jamais le viewport.
4. Le viewport est une fenêtre glissante sur un carousel circulaire.
