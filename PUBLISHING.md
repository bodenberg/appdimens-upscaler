# Publishing

[`publish.yml`](.github/workflows/publish.yml) sends three crates to crates.io: `appdimens-upscaler`,
`appdimens-upscaler-codecs` and `appdimens-upscaler-cli`. It runs only when somebody starts it. The C interface is
not on crates.io, because other crates cannot depend on a C library; it is built from this repository.

**A published version cannot be replaced.** Keys never go into a file, a chat or a log, only into the GitHub page below.

## Access

**First release.** crates.io accepts a new crate only with a token:

1. Create one at [crates.io/settings/tokens/new](https://crates.io/settings/tokens/new) with the scope `publish-new`, the
   crate pattern `appdimens-upscaler*` and a short expiration. The account needs a confirmed email address.
2. Save it as the secret `CARGO_REGISTRY_TOKEN` in the
   [settings of this repository](https://github.com/bodenberg/appdimens-upscaler/settings/secrets/actions).

**Later releases** need no key. After the first one:

1. In the settings of each crate on crates.io, "Trusted Publishing", add GitHub: owner `bodenberg`, repository
   `appdimens-upscaler`, workflow `publish.yml`, no environment.
2. Delete the secret `CARGO_REGISTRY_TOKEN`. While it exists, the workflow uses it.

## Release

1. In a pull request, set the version in the `Cargo.toml` of the workspace and in the dependencies between the crates,
   update `Cargo.lock` and `CHANGELOG.md`, and make `README.md` and `LLMS.txt` say how to install it from crates.io.
2. Merge it with the CI green and create the tag `v<version>` on `main`.
3. Start [publish](https://github.com/bodenberg/appdimens-upscaler/actions/workflows/publish.yml) on that tag. Without
   "publish" it packages and builds everything and sends nothing. With "publish" it also publishes.

The workflow refuses a branch, a tag of another version, and documents that still say that nothing is published.
crates.io limits how many new crates an account may add in a short time. If a release stops halfway, start it
again later: it continues with the crates that are missing.
