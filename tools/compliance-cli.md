# compliance-cli

`tools/compliance-cli` wraps the common `stellar contract invoke` operations for the
allowlist, denylist, jurisdiction, freeze, and pause admin flows.

Copy `tools/compliance-cli.env.example` to `compliance-cli.env` and fill in the
deployed contract IDs and local Stellar identity:

```env
ALLOWLIST_CONTRACT_ID=C...
DENYLIST_CONTRACT_ID=C...
JURISDICTION_CONTRACT_ID=C...
CIRCUIT_BREAKER_CONTRACT_ID=C...
STELLAR_NETWORK=testnet
STELLAR_SOURCE=my-testnet-key
STELLAR_ADMIN=G...
```

Examples:

```sh
node tools/compliance-cli allowlist add GUSER
node tools/compliance-cli allowlist remove GUSER
node tools/compliance-cli denylist add GUSER
node tools/compliance-cli jurisdiction set GUSER US
node tools/compliance-cli jurisdiction remove GUSER US
node tools/compliance-cli freeze freeze GUSER --contract allowlist
node tools/compliance-cli freeze unfreeze GUSER --contract allowlist
node tools/compliance-cli pause pause --contract denylist
node tools/compliance-cli pause unpause --contract jurisdiction
node tools/compliance-cli check-address GUSER
```

Use `--config <file>` to select another environment or JSON config file.
Use `--dry-run` to print the exact Stellar CLI command without submitting it.

## Shell completion

The `completion <shell>` subcommand prints a completion script for `bash` or `zsh`
to stdout. It does not require a config file or network access.

```sh
node tools/compliance-cli completion bash
node tools/compliance-cli completion zsh
```

### bash

Load the completion into the current shell:

```sh
source <(node tools/compliance-cli completion bash)
```

To install it permanently, write the script to a directory that is sourced by your
shell startup files (for example `~/.bash_completion.d`) and source it from
`~/.bashrc`:

```sh
mkdir -p ~/.bash_completion.d
node tools/compliance-cli completion bash > ~/.bash_completion.d/compliance-cli
echo 'source ~/.bash_completion.d/compliance-cli' >> ~/.bashrc
```

Open a new shell (or `source ~/.bashrc`) to pick up the completion.

### zsh

Write the completion script to a directory on your `$fpath` (for example
`~/.zsh/completions`), then run `compinit`:

```sh
mkdir -p ~/.zsh/completions
node tools/compliance-cli completion zsh > ~/.zsh/completions/_compliance-cli
```

Make sure the directory is on `$fpath` before `compinit` runs in `~/.zshrc`:

```zsh
fpath=(~/.zsh/completions $fpath)
autoload -Uz compinit && compinit
```

Open a new shell (or run `compinit` again) to pick up the completion.
