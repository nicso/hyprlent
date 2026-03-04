# hyprlent — spécification fonctionnelle

## 1. Concept central

hyprlent organise les fenêtres ouvertes sur chaque écran sous la forme d'un
**carrousel horizontal**.

Imaginez toutes vos fenêtres posées côte à côte sur une longue bande.  L'écran
est une fenêtre de visualisation qui ne montre qu'une portion de cette bande à
la fois.  Vous faites glisser la bande vers la gauche ou la droite pour amener
une autre fenêtre au centre.  Les fenêtres hors du champ de vision restent
présentes — elles sont simplement représentées par de fines tranches sur les
bords de l'écran, appelées **bandeaux**, sur lesquelles le titre de la fenêtre
est inscrit à la verticale.

```
  ┌──────┐ ┌──────────────────────────────────┐ ┌──────┐ ┌──────┐
  │  B   │ │                                  │ │  D   │ │  E   │
  │ [doc]│ │           C  (active)            │ │ [doc]│ │ [doc]│
  │      │ │                                  │ │      │ │      │
  └──────┘ └──────────────────────────────────┘ └──────┘ └──────┘
   bandeau         fenêtre focalisée             bandeau  bandeau
```

Faire tourner le carrousel vers la gauche amène B au centre ; D, E et les
suivantes continuent de dépasser sur la droite.

Chaque écran possède son propre carrousel indépendant.

---

## 2. La bande de fenêtres

### Ordre

Les fenêtres d'un écran forment une liste ordonnée.  Cet ordre est stable : il
ne change que si l'utilisateur le modifie explicitement, ou si une fenêtre est
ouverte ou fermée.

Quand une nouvelle fenêtre apparaît, elle s'insère juste après la fenêtre
actuellement active, pas en fin de liste.

### Wrap

La liste est circulaire : naviguer à gauche depuis la première fenêtre amène à
la dernière, et vice-versa.

---

## 3. Modes d'affichage

### Mode carrousel (défaut)

Une seule fenêtre occupe presque tout l'écran.  Toutes les autres sont
représentées par des bandeaux sur les bords.  C'est le mode par défaut.

### Mode mosaïque

Plusieurs fenêtres sont affichées côte à côte simultanément.  Le nombre de
fenêtres visibles à la fois est configurable par écran (par défaut : 3).  Les
fenêtres qui ne rentrent pas dans cette fenêtre de visualisation restent
représentées en bandeaux sur les bords.

La fenêtre active occupe une fraction de l'espace (configurable, par défaut
60 %) ; les autres fenêtres visibles se partagent le reste à parts égales.

Le carrousel fonctionne de la même façon dans ce mode : faire défiler déplace
la fenêtre de visualisation le long de la bande pour garder la fenêtre active
visible.

### Basculer entre les modes

L'utilisateur agrandit ou réduit la fenêtre active par paliers :
`⅓ → ½ → ⅔ → plein écran`.

- Quand la fenêtre est à plein écran : mode carrousel.
- Quand elle est à n'importe quelle fraction inférieure : mode mosaïque.

Réduire en dessous du minimum (`⅓`) minimise la fenêtre et la retire de la
bande.

La taille choisie pour une application est mémorisée : la prochaine fenêtre du
même programme démarrera à la même taille.

---

## 4. Les bandeaux

Un bandeau est une fine tranche verticale affichée sur le bord de l'écran à la
place d'une fenêtre qui n'est pas dans la zone visible.

Il affiche le titre de la fenêtre qu'il représente, écrit de bas en haut.
Quand le titre est de la forme `document — Application`, le nom de
l'application est affiché en gras et le nom du document en secondaire.

Cliquer sur un bandeau amène cette fenêtre au centre, comme si l'utilisateur
avait navigué jusqu'à elle au clavier.

---

## 5. Multi-écrans

Chaque écran a sa propre bande indépendante.

L'utilisateur peut déplacer le focus d'un écran à l'autre (gauche, droite,
haut, bas).  Quand il revient sur un écran, c'est la dernière fenêtre active
sur cet écran qui est mise en avant.

Il peut aussi envoyer la fenêtre active vers un écran voisin : elle quitte la
bande de l'écran source et rejoint celle de l'écran destination.

Lors du changement d'écran, le curseur de la souris se déplace automatiquement
vers l'écran cible, afin que les nouvelles applications s'y ouvrent.

---

## 6. Animations

Tous les déplacements de fenêtres sont animés.  La transition dure environ
120 ms et suit une courbe d'accélération qui démarre et finit doucement
(easing).

Si une animation est interrompue par une nouvelle commande, elle repart depuis
la position courante sans saut visible.

---

## 7. Bordure de la fenêtre active

La fenêtre active est visuellement distinguée par une bordure colorée
(cyan par défaut).  Quand elle perd le focus, la bordure revient à l'apparence
système par défaut.

---

## 8. Commandes

| Action | Effet |
|--------|-------|
| Naviguer gauche / droite | Faire tourner le carrousel ; la fenêtre voisine devient active. |
| Agrandir la fenêtre active | Passer au palier supérieur (⅓ → ½ → ⅔ → plein écran). |
| Rétrécir la fenêtre active | Passer au palier inférieur ; en dessous du minimum : minimiser. |
| Définir le nombre de tiles | Fixer le nombre de colonnes visibles en mode mosaïque pour l'écran courant. |
| Déplacer gauche / droite dans la bande | Échanger la fenêtre active avec sa voisine (réorganiser, pas naviguer). |
| Focus écran gauche / droite / haut / bas | Déplacer le focus vers l'écran voisin. |
| Envoyer vers écran gauche / droite / haut / bas | Déplacer la fenêtre active vers l'écran voisin. |
| Fermer | Fermer la fenêtre active. |

---

## 9. Persistance

Les réglages suivants survivent au redémarrage de l'application :

- Le nombre de colonnes visibles par écran.
- La taille (fraction) associée à chaque application.
- Tous les paramètres visuels (largeur des bandeaux, durée des animations,
  couleur de bordure, liste d'exclusions, etc.).
