---
name: envpaste
description: Get secrets (API keys, tokens, passwords, connection strings) from the human through a one-time envpaste link instead of the chat, and generate internal secrets into .env files. Use when a task needs a credential the human holds, when you are about to ask the human to paste one, or when a .env needs values filled in.
---

# envpaste

envpaste carries secrets from the human to a file without passing through this conversation. You name the values; the human fills a one-time web form; the values arrive end-to-end encrypted and the `envpaste` CLI writes them straight to where they belong. You work with **names only**.

## Steps

1. **Sort** each needed value:
   - *Internal*: you may invent it (database passwords, JWT or session signing keys, webhook secrets your own code checks). Generate it: `envpaste gen DB_PASSWORD JWT_SECRET --out .env`.
   - *External*: only the human has it (provider API keys, bot tokens, OAuth client secrets, existing passwords). Request it in step 2.

   Done when every value is on one side or the other.

2. **Request** all external values in one batch, with a hint saying where to find each:

   ```sh
   envpaste request --title "shop-api: payments" \
     'STRIPE_SECRET_KEY:Stripe dashboard → Developers → API keys → Secret key' \
     'STRIPE_WEBHOOK_SECRET?:Stripe → Webhooks → your endpoint → Signing secret' \
     --pattern 'STRIPE_SECRET_KEY=^sk_(test|live)_'
   ```

   `NAME?` marks an optional value. `--pattern` shows a format warning on the page.

3. **Hand over** the link and the check code from the output, word for word, with one sentence on what the values are for. The human compares the check code with the one on the page. Done when the human has both.

4. **Wait**: `envpaste wait <id>`. Exit 0: filled. Exit 3: not yet; the link still works, so run `wait` again or check in with the human. Exit 2: the request is gone (expired or cancelled) and its link is dead. If the human didn't cancel it, repeat the same `request` right away and hand over the new link and check code, saying that they replace the old ones.

   A link works for 4 hours by default. When the human will be away longer, request with `--ttl 24h`.

5. **Deliver** the values straight to their destination:
   - dotenv file: `envpaste pull <id> --out .env` (merges; other lines stay as they are)
   - any other consumer, through a pipe: `envpaste pull <id> --stdout --format raw --key STRIPE_SECRET_KEY | gh secret set STRIPE_SECRET_KEY`

6. **Report by name**: tell the human which names went where, and which optional ones were left empty. Done when every requested name is accounted for.

## Names, not values

Every secret stays a name in your context:

- Use secrets through the program that reads them: start the app, run the tests, run the deploy.
- `pull --stdout` always ends in a pipe or a redirect.
- Check that a secret is set by its name: `grep -c '^STRIPE_SECRET_KEY=' .env`.
- Keep `.env.example` with names and empty values in the repo, and `.env` in `.gitignore`.

If the human pastes a secret into the chat anyway, it is now in the transcript: write it where it belongs, then suggest rotating it and sending the new one through an envpaste link.

## Setup problems

- `envpaste: command not found`: the human installs it, see https://github.com/darksiderkos/envpaste#install
- `no server` or `no agent token`: the human sets `ENVPASTE_URL` and `ENVPASTE_TOKEN` in the environment or in `~/.config/envpaste/env`.
- Blocked by a sandbox or permission prompt: envpaste needs network access and write access to `~/.local/state/envpaste` and to the target file; ask the human to allow `envpaste` commands.

`envpaste help` lists every command and option.
