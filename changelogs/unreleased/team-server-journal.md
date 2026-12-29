# A team server writes to its journal

- `dit serve` now prints sync problems, failed sign-ins and password resets, so `journalctl -u dit`
  shows them. Before, it printed none of them.
- A failed sign-in gives the address it came from. It names the person only when that alias
  exists, because people sometimes type a password there. Passwords and link tokens are never
  printed.
- `RUST_LOG` changes what is printed.
