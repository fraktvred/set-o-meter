# Set-o-meter

A small desktop app for DJs. It reads your library and shows how long a playlist plays as a mixed set, with the
overlap of each transition taken from your cues.

- Reads rekordbox 6/7, rekordbox XML, Serato, Traktor, Engine DJ and Mixxx. It never writes to a library.
- macOS, Windows and Linux.
- Free and open source, under the MIT licence.

Work in progress: no release yet.

## Develop

```sh
uv run set-o-meter          # your library
uv run set-o-meter --demo   # an invented one
uv sync
uv run pytest
uv run ruff format && uv run ruff check
```
