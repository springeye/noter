# Domain Docs Layout and Consumption Rules

## Layout
- **single-context**: a single context, not split into domains.
- Root `GLOSSARY.md`: the domain glossary.
- `docs/adr/ADR-nnn-*.md`: architecture decision records, with incrementing numbers.

## Consumption rules
- When domain terminology is involved, read the root `GLOSSARY.md` first.
- For architecture decisions, consult `docs/adr/` first.
- To write a new ADR: create a new file with the next incrementing number (`ADR-<nnn>-<slug>.md`); do not modify existing ADRs.
- New term definitions go into `GLOSSARY.md` the first time they are defined; do not repeat the definition in code comments.
