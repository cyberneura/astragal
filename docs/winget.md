# Publishing Astragal on winget

winget packages live in [microsoft/winget-pkgs](https://github.com/microsoft/winget-pkgs),
not in a repository we own (unlike the Homebrew tap). Each version is a pull request
there, which Microsoft's bots validate (installer download, SHA-256, a Defender scan,
a silent install in a sandbox) before a moderator merges it. The package identifier is
`Cyberneura.Astragal`.

```
winget install Cyberneura.Astragal
```

## Submitting a version

Submission is done by hand from a Mac, after the version's Release is published:

```shell
brew install komac   # once
pnpm winget:submit         # the version in src-tauri/tauri.conf.json
pnpm winget:submit 1.4.3   # or a given version
```

| Piece | Where |
|---|---|
| Fork of `microsoft/winget-pkgs` | `cyberneura/winget-pkgs` |
| Token | `gh auth token` of the logged-in `gh` account (must be able to push to the fork) |
| Script | `scripts/winget-submit.sh` |

The script finds the NSIS installer in the Release, syncs the fork, and runs
`komac update Cyberneura.Astragal --version <v> --urls <installer> --submit`. Komac
downloads the installer, fills in the SHA-256 and the installer metadata, pushes a branch
to the fork and opens the pull request. Before that, it stops if the version is already in
winget-pkgs or a pull request for it is open.

Komac leaves one branch per version in the fork. Run `komac cleanup --only-merged` now and then to
delete the merged ones (with the same `GITHUB_TOKEN` and `KOMAC_FORK_OWNER=cyberneura`).

### Why it is not automated

Opening a pull request on `microsoft/winget-pkgs`, a repository we do not own, needs a
classic personal access token: fine-grained tokens cannot do it (see Komac's README and
russellbanks/Komac#310; Microsoft's wingetcreate has the same requirement). The cyberneura
organization does not allow classic tokens, and allowing them for the whole organization
was judged worse than one manual step per release. The OAuth token that `gh` uses is
accepted, but it expires within hours, so it cannot be stored as a CI secret.

## The first submission

Komac's `update` only works for packages that are already in winget-pkgs, and
`komac new` asks interactive questions (install modes, upgrade behavior, commands, ...)
that have no command line flags, so it cannot be scripted. The first version was submitted
by writing the three manifests by hand and opening the pull request from a local
checkout of the fork. If the package ever has to be created again (a new identifier,
for example), the same steps apply:

1. Write `Cyberneura.Astragal.yaml`, `Cyberneura.Astragal.installer.yaml` and
   `Cyberneura.Astragal.locale.en-US.yaml` for the version. `komac analyse
   <installer.exe>` prints the installer part (type, product code, Apps & Features
   entries). Set `Architecture: x64` yourself: the NSIS stub is a 32-bit program, so the
   PE header says `x86`, while Komac's `update` takes the architecture from the `x64` in
   the download URL.
2. Put them under `manifests/c/Cyberneura/Astragal/<version>/` on a branch of
   `cyberneura/winget-pkgs` and open a pull request to `microsoft/winget-pkgs` titled
   `New package: Cyberneura.Astragal version <version>`.
3. Answer the validation bot if it asks for changes. Once the pull request is merged,
   `pnpm winget:submit` handles every later version.

Things the manifests depend on:

- The installer is the NSIS `*_x64-setup.exe` that `release.yml` uploads. It installs
  per user into `%LocalAppData%\Astragal`, needs no administrator rights, and supports
  the silent switch `/S` that winget uses. It is not code-signed.
- The Apps & Features `Publisher` comes from `bundle.publisher` in
  `src-tauri/tauri.conf.json` (`Cyberneura`). Installers before 0.7.1 registered it as
  `cyberneura`, the default Tauri derives from the bundle identifier.
- The `License` field is `MIT`, matching the `LICENSE` file in this repository.
