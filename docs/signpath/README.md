# Reproducing the Ondaero source map

The [inventory](source-map.csv) compares Git object contents at fixed commits. It is independent of the current checkout, machine line endings, modification dates and branch tips. The [origin report](../PROJECT_ORIGIN.md) summarizes the result.

## Run

Use Git and Python 3.9 or newer. From the root of the Windows checkout containing this folder, either supply existing repositories or clone the other public repositories into a separate directory. The Windows clone needs the full history through v0.7.7. The original repository needs both `c231ab6` and its parent.

```powershell
git clone https://github.com/zickrian/isle.git ../isle
git clone https://github.com/ondaero/ondaero.git ../original
git clone https://github.com/ondaero/ondaero-core.git ../core
python docs/signpath/source_map.py --isle ../isle --original ../original --windows . --core ../core --out ../recheck.csv
git diff --no-index --ignore-space-at-eol docs/signpath/source-map.csv ../recheck.csv
```

The script makes no network calls. It checks the parent of the first Ondaero change and the locked core revision. The output has one row per tracked Windows or shared repository file, sorted by repository group and path. A match should yield no diff.

## Reading the columns

- `current_path` is the path at Windows v0.7.7 or in the locked core. `candidate_path` is a possible predecessor. Crate directory names map back to Isle. Shared icons map to gnome-extension/icons, palette and mascot sources to gnome-extension/src, and artwork notices to gnome-extension. Windows packaging names map from ondaero.* to isle.*. Remaining paths use direct correspondence.
- `vs_Isle_1.8.6` and `vs_original_c231ab6` compare that candidate with the current file. `vs_windows_import_db11361` instead checks the current Windows path at the extraction commit. It is inapplicable to the core repository.
- `identical` means equal bytes. `CRLF only` means equal after replacing CRLF with LF in text. `crate text only` allows LF normalization and the two literal substitutions described in the origin report. `different` includes formatting changes. `no path` means the mapped location is absent.
- `same_Rust_content_in_Isle_LF` lists any upstream Rust file with the same contents after LF normalization, even outside the mapped directory. Blank cells indicate no such match or a non-Rust file.

The script maps current files to candidates. It does not enumerate deleted files, infer authorship, detect partial reuse or establish that a file was reviewed. For example, the original Windows task and assistant logic can inform a newly named file. Inspect the source and its history separately. The snapshot excludes third-party Cargo source trees, server and mobile repositories, and generated binaries.
