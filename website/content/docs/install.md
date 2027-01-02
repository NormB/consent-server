+++
title = "Install"
description = "Ready programs and packages for Linux, a container image, or cargo, and how to check where they came from."
weight = 8

[extra]
group = "start"
+++

There are four ways to install the programs. Take the first one if you have Debian or Ubuntu, and the second one on any
other Linux:

| Way | Needs |
|---|---|
| [Package](#debian) | Debian or Ubuntu, on x86_64 or aarch64 |
| [Program](#program) | Linux on x86_64 or aarch64, of any age |
| [Container](@/docs/container.md) | Docker or another program for containers. It has the server only |
| [cargo](#cargo) | Linux or another Unix, Rust and a C compiler |

`consent-server` is the server. `consent-client` asks it. **The machine of your telephone system or of your recorder needs only
the client.**

## The package {#debian}

Download both packages, and compare them with their checksums:

<!-- docs-test: skip it changes the machine -->
```sh
url=https://github.com/NormB/consent-server/releases/download
arch=$(dpkg --print-architecture)
curl -fsSLO $url/consent-server-v0.4.3/consent-server_0.4.3-1_$arch.deb
curl -fsSLO $url/consent-client-v0.4.2/consent-client_0.4.2-1_$arch.deb
curl -fsSL $url/consent-server-v0.4.3/SHA256SUMS $url/consent-client-v0.4.2/SHA256SUMS \
  | sha256sum -c --ignore-missing
```

```text
consent-server_0.4.3-1_<arch>.deb: OK
consent-client_0.4.2-1_<arch>.deb: OK
```

If a line does not say `OK`, the download is broken: delete the file and get it again. Then install them:

<!-- docs-test: skip it changes the machine -->
```sh
sudo apt install ./consent-server_0.4.3-1_$arch.deb ./consent-client_0.4.2-1_$arch.deb
consent-server --version
consent-client --version
```

The package of the server also makes the user `consent`, the directories `/etc/consent-server` and
`/var/lib/consent-server`, and a [unit for systemd](@/docs/service.md#4-the-unit). **It starts nothing.** The server needs rules, tokens, a
certificate and a second disk first: [run it as a service](@/docs/service.md).

## The program {#program}

<!-- docs-test: skip it changes the machine -->
```sh
url=https://github.com/NormB/consent-server/releases/download
cpu=$(uname -m)-unknown-linux-musl
curl -fsSLO $url/consent-server-v0.4.3/consent-server-0.4.3-$cpu.tar.gz
curl -fsSLO $url/consent-client-v0.4.2/consent-client-0.4.2-$cpu.tar.gz
curl -fsSL $url/consent-server-v0.4.3/SHA256SUMS $url/consent-client-v0.4.2/SHA256SUMS \
  | sha256sum -c --ignore-missing
```

```text
consent-server-0.4.3-<cpu>-unknown-linux-musl.tar.gz: OK
consent-client-0.4.2-<cpu>-unknown-linux-musl.tar.gz: OK
```

If both say `OK`, unpack and install them:

<!-- docs-test: skip it changes the machine -->
```sh
tar -xzf consent-server-0.4.3-$cpu.tar.gz
tar -xzf consent-client-0.4.2-$cpu.tar.gz
sudo install consent-server-0.4.3-$cpu/consent-server \
  consent-client-0.4.2-$cpu/consent-client /usr/local/bin/
consent-server --version
consent-client --version
```

You can delete the archives and the directories now. The programs are static, so they need no library of the system. The archive
of the server also has the [unit for systemd](@/docs/service.md#4-the-unit), in the folder `systemd`. Beside each archive on the
[page of the releases](https://github.com/NormB/consent-server/releases) is a list of the crates in the program (SBOM).

You have no `sudo`? Put the two programs into `~/.local/bin`. That is enough for [get started](@/docs/getting-started.md).

## With cargo {#cargo}

This builds the programs from their source. You need [Rust](https://rustup.rs/) 1.89 or later and a C compiler. On Debian and
Ubuntu, `sudo apt install build-essential` gets the compiler.

<!-- docs-test: skip it installs the published programs, and the test runs those of this tree -->
```sh
cargo install --locked consent-server
cargo install --locked consent-client
```

This takes some minutes. Do not put both names into one command: if cargo was used on this machine before, it can take an old
version of the second one. The programs are in `~/.cargo/bin`.

## Check where a release came from {#check}

A checksum shows that a download is complete. It does not show who made it. So each release also has a signed statement of the
commit and the workflow that made its files. The [GitHub CLI](https://cli.github.com/) checks it, and needs `gh auth login` first:

<!-- docs-test: skip it needs an account at GitHub -->
```sh
gh release download consent-server-v0.4.3 --repo NormB/consent-server --dir release
cd release
sha256sum -c SHA256SUMS
for file in *.deb *.tar.gz *.crate; do
  gh attestation verify $file --repo NormB/consent-server \
    --bundle consent-server-0.4.3.intoto.jsonl \
    --signer-workflow NormB/consent-server/.github/workflows/release.yml
done
```

Each file has to end with `Verification succeeded!`. For the client, put `consent-client` in the place of `consent-server`, and
`0.4.2` in that of `0.4.3`, in the name of the release and of the bundle.

## Update

**From 0.4 to 0.5 take [its own page](@/docs/update-0-5.md),** because the database changes. For every other step read the [changelog](@/docs/changelog.md), stop
the server, and copy the database and the stop log together, with `/etc/consent-server`. Then install the new package or program in the same way, and restart the server:

<!-- docs-test: skip it changes the machine -->
```sh
sudo systemctl restart consent-server
```

The package does not restart it, because a new version can change the database, and the copies are the only way back. Then see
which version runs. `/ready` and the log do not say it, but the [numbers](@/docs/monitoring.md#metrics) do:

<!-- docs-test: skip there is no such server -->
```sh
curl -s http://127.0.0.1:9095/metrics | grep '^consent_build_info'
```

### From an installation by hand to the package {#from-by-hand}

Before 0.4.2 there was no package. The program was in `/usr/local/bin`, and the unit in `/etc/systemd/system`. **Both go before
those of the package,** so the old version would go on, also after a restart. The package warns if they are there. Make a backup, then
install the package. **Two things come before the next step:**

- `consent-client` has a package of its own. If you use the client on this machine, install that too.
- If you had changed the unit, write the same changes with `sudo systemctl edit consent-server`. They then hold for the unit of the
  package too.

Then remove the old ones. Your data, the rules and the tokens stay where they are:

<!-- docs-test: skip it changes the machine -->
```sh
sudo systemctl disable consent-server
sudo rm /etc/systemd/system/consent-server.service
sudo rm -f /usr/local/bin/consent-server /usr/local/bin/consent-client
sudo systemctl daemon-reload
sudo systemctl enable consent-server
sudo systemctl restart consent-server
hash -r
consent-server --version
```

## Uninstall

<!-- docs-test: skip it changes the machine -->
```sh
sudo apt remove consent-server consent-client
```

Without the package: `sudo rm /usr/local/bin/consent-server /usr/local/bin/consent-client`, or
`cargo uninstall consent-server consent-client`. **The database, the stop log and `/etc/consent-server` stay,** also with
`apt purge`. They say who said no. Delete them yourself if nobody needs them any more.

## If it does not work

- [`command not found`](@/docs/errors.md#command-not-found)
- `curl: (22) The requested URL returned error: 404`: there is no program for your processor. `uname -m` has to print
  `x86_64` or `aarch64`. Use cargo on any other.
- `Exec format error`: the program is for another processor.

## Next

- [Get started](@/docs/getting-started.md): play a call on your own machine.
- [Run it as a service](@/docs/service.md): a server that stays.
