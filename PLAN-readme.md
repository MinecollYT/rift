# German README (branch docs/readme-de)

- [x] `README.de.md`: full German translation of `README.md`
- [x] Language switch below the badges in both files (`English · Deutsch`, pattern from Arke)
- [x] German README images in `docs/screenshots/de/` (same file names), taken with
  `scripts/audit-tour.ps1 -Readme -Lang de` (dark, plus light for `hero-light.png` and
  `file-permissions-light.png`); every image checked. GIFs in `docs/animations/` stay English.
- [x] README "Building from source": note on `-Lang de`
- [ ] Manual (Jonas): open both READMEs on GitHub after the merge, in light and dark mode: language
  links work both ways, all German images load, the hero switches with the theme, anchors in the
  German table of contents ("Alle Funktionen", "Standard-Tastenkürzel", "Sicherheitsmodell",
  "Lizenz") jump correctly.

## For the main session: add to CLAUDE.md "Keep these current"

CLAUDE.md is gitignored and not in the worktree. Add this line under the existing "Keep these
current" bullet:

```
- `README.de.md` is the German translation of `README.md`: every README change goes into both in the same commit (natural German, real umlauts). German README images live in `docs/screenshots/de/` (same file names, `scripts/audit-tour.ps1 -Readme -Lang de`).
```
