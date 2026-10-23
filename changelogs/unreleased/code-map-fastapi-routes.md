# FastAPI routes read against the specs

- A route decorator is a declared operation: `@router.get("/{job_id}/assets")`, with the
  router's own `APIRouter(prefix=…)` in front. Declared routes join `dit code api` beside
  path literals, so a route no registered spec describes is an orphan.
- `dit code api` also lists operations **with no handler at all** — endpoints the spec
  promises and nothing in the code serves — beside orphans and operations called but
  proven nowhere; `dit morse check` counts all three.
- A prefix given where the router is mounted (`include_router(…, prefix=…)`) lives in
  another file and is not resolved: such routes keep their in-file path.
