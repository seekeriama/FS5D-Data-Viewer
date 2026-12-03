# FS5D Data Viewer: guide for Claude Code

## Project
- Main version: **Rust + egui** in `rust/` (`rust/Cargo.toml`, source in `rust/src/*.rs`). The Python version in the
  root folder (`fs5d_viewer.py`, `myisam.py`, `defectbin.py`…) is the old one and is no longer developed.
- Reads ISRA FS5D scanner period data (MyISAM 5.0.44, `*.db.fs5d.zip`) and `.bin` / `.bmp` images. Period data is
  read only; the defect library (Library) is the only place the program writes.
- Sample data outside the repo: `G:\Claude\4. Scanner 5D\samples` (recipe V3.4 .xml, Toolkit Excel files, 664 `.bin`
  files of T4, FS5D_Simulator results, source `fs5d_sim\fs5d_sim.py`) and `G:\Claude\4. Scanner 5D\5D MySQL` (real
  periods).

## Checks on this machine
- `cd rust; cargo check --all-targets` runs and must be clean (no errors, no new warnings in edited files).
- **MSVC** toolchain, the same as GitHub Actions: rustup `stable-x86_64-pc-windows-msvc` (`%USERPROFILE%\.cargo\bin`)
  + VS 2022 Community with the MSVC build tools and Windows SDK. `cargo build --release` and `cargo test` work.
  Local exe: `rust\target\release\FS5D_Viewer.exe`.
- The old Rust GNU toolchain is still installed (`C:\Program Files\Rust stable GNU 1.100`, cannot link). If
  `rustc -vV` reports `host: x86_64-pc-windows-gnu`, put `%USERPROFILE%\.cargo\bin` first in PATH before calling
  `cargo`.
- Pure modules (no egui dependency) can still be tested quickly with a `rustc --edition 2021 --test` harness in the
  scratchpad folder, with stub modules for their dependencies.
- Release exe: workflow **Build FS5D_Viewer (Rust)** (`build-rust.yml`, run by hand with `workflow_dispatch`, pick
  the branch); creating a Release makes the workflow build and attach the exe. Do not add workflows that run on push.
- Python 3.14 is installed but without openpyxl: read `.xlsx` with zipfile + xml (standard library), run `python -I`.

## Conventions
- Keep each file's line endings (many `.rs` files and the README use CRLF).
- Code, comments, identifiers, docs and commit messages in English, so colleagues abroad can read them. The README
  exists in two languages: `README.md` (English) and `README.vi.md` (Vietnamese, using the Vietnamese UI labels),
  linked to each other on the first line; a change to one must be made in the other too.
- UI: the Library, Classification and Simulate tabs are English only; everything else is bilingual through
  `tr(vi, "…", "…")` (Vietnamese first, then English). The Vietnamese UI is required: never remove it. Errors from
  layers without access to the UI language put both in one string: `"<Vietnamese> / <English>"`.
- No new crates without asking the user.
- One branch per feature (`feat/…`, `fix/…`, `docs/…`, `chore/…`), merged into `main` through a pull request.
- **Ask before committing, pushing, merging a PR or creating a Release.** Do not call Gemini / Antigravity.
- Check just enough: one meaningful check, then report; do not run repeated test rounds unless asked.

## Verified facts (do not re-derive)
- Feature number in the recipe (`lFeatureValueIndex`) = position in the feature block + 19; numbers 0–18 are fields
  of the `defect` table (0 Side, 1 Bank, 10 Area…). 564/564 features match the values in the Toolkit Excel file.
- Simulate (`rust/src/simulate.rs`) must give the same result as `fs5d_sim.py`: float32 comparison, empty cell = 0,
  text = false, the first matching rule set decides the type. Recipe V3.4 on the 664 T4 defects: 664/664 identical.
  Rerun this comparison after changing the engine.
- Damaged files (MyISAM, `.bin`, BMP) must return an error, never panic. Disk / network-drive reads never run on the
  UI thread (use `app.spawn`).
- Plate ID (`rust/src/plate.rs`): lane 1 = leftmost plate on the map = largest CW (the map X axis is reversed); cut
  number = cross cut (`webevent` EventType 11) counted from the start of the period.

## Model coordination
The main session (**Opus**) coordinates: understands the request, writes the spec, hands out work, reviews results.
High-volume work goes to subagents.

| Subagent | Model | Use for |
|---|---|---|
| code-scout | Haiku | Find files, summarise existing code (read only) |
| data-checker | Haiku | Batch-check data files (CSV, .bin, .xlsx, .xml) against a checklist |
| rust-implementer | Sonnet | Write / change code from an approved spec |
| test-writer | Sonnet | Write tests from the spec and acceptance criteria |
| code-reviewer | Opus | Independent review of the diff before commit |

### Workflow per feature
1. **Survey**: call `code-scout` if the relevant code is not known yet; do not read the whole repo yourself.
2. **Spec** (Opus): goal; files to change; input / output data with examples; error behaviour; acceptance criteria;
   what must NOT be done. Ask the user about ambiguities with a large impact.
3. **Implement**: spec to `rust-implementer`; the same spec to `test-writer` (in parallel if they do not edit the same
   files).
4. **Machine check**: `cargo check --all-targets`, `cargo test`; to try the UI, `cargo build --release` locally (the
   GitHub workflow only for releases or when the user asks).
5. **Data check**: when there are sample output files, give them to `data-checker` with a checklist from the spec.
6. **Review**: Opus reads the diff itself (small changes) or calls `code-reviewer` (large, multi-file changes).
7. **Escalate**: a subagent fails twice on the same task → Opus does that part itself or rewrites the spec more
   clearly.

### Principles
- A spec for a subagent must be self-contained (subagents do not see the conversation): absolute paths, the relevant
  code excerpts, acceptance criteria; do not paste the whole repo.
- Do not trust a subagent's report without checking: read the diff, run `cargo check`.
- Long continuous reasoning (decoding a file format, hard debugging, matching logic with other software) is done by
  Opus itself.
