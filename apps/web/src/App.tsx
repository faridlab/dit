// Application root. Two jobs only: own the query client, and decide how this
// page gets in: a local server's token (URL fragment -> sessionStorage ->
// gate), or a team server's sign-in (ADR 0037), which rides a cookie.
//
// Rules this UI must never break, restated where they bite:
//  - A local server's token rides the Authorization header (never a cookie,
//    so a malicious page cannot make the browser send it cross-origin). A
//    team server's session is an HttpOnly, SameSite=Strict cookie the page
//    never sees.
//  - Markdown is rendered by the server; the client only injects HTML the
//    server already sanitized.
//  - Heavy editors load lazily so the first paint stays small.

import { useEffect, useMemo, useState } from "react";
import {
  MutationCache,
  QueryCache,
  QueryClient,
  QueryClientProvider,
} from "@tanstack/react-query";
import { Toaster } from "sonner";
import { AppShell } from "./components/AppShell";
import { TokenGate } from "./components/TokenGate";
import { isResetLink, TeamGate } from "./components/TeamGate";
import { Loading } from "./components/states";
import { ApiError, probeSession, setTeamServer } from "./lib/api";
import { captureTokenFromLocation, clearToken, getToken, setToken } from "./lib/auth";
import { useTheme } from "./lib/theme";
import { useStarredSync } from "./lib/starred";

/** How this page gets in: still asking the server, open, a team server's
 *  sign-in, or a local server's token. */
type Gate = "asking" | "open" | "sign-in" | "token";

function isAuthExhausted(error: unknown): boolean {
  return error instanceof ApiError && error.status === 401;
}

export function App() {
  // Toasts follow the resolved theme; the rest of the UI themes itself via
  // the stylesheet and the data-theme stamp on <html>.
  const theme = useTheme();
  // Two tabs on the same workspace share one shortlist.
  useStarredSync();

  // The token may arrive as `#token=...` on the very first load. Capture and
  // scrub it before anything renders with a half-parsed fragment URL. A
  // token means a server on this machine; without one, ask the server what
  // it is before showing any gate.
  const [gate, setGate] = useState<Gate>(() => {
    captureTokenFromLocation();
    return getToken() !== null ? "open" : "asking";
  });

  useEffect(() => {
    if (gate !== "asking") return;
    let live = true;
    void probeSession().then((probe) => {
      if (!live) return;
      if (probe.kind === "local") {
        setGate("token");
        return;
      }
      setTeamServer(true);
      setGate(probe.kind === "signed-in" && !isResetLink(window.location.hash) ? "open" : "sign-in");
    });
    return () => {
      live = false;
    };
  }, [gate]);

  // A rejected session: a local token went stale (the server restarted), or
  // a team session ended (signed out elsewhere, removed, expired). Show the
  // way back in instead of hammering 401s; both caches share the reaction so
  // queries and mutations behave the same way.
  const onCacheError = (error: unknown) => {
    if (isAuthExhausted(error)) {
      clearToken();
      setGate("asking");
    }
  };

  const queryClient = useMemo(
    () =>
      new QueryClient({
        queryCache: new QueryCache({ onError: onCacheError }),
        mutationCache: new MutationCache({ onError: onCacheError }),
        defaultOptions: {
          queries: {
            // One retry absorbs a server restart blip; more just delays the
            // error state people need to see.
            retry: 1,
            refetchOnWindowFocus: false,
          },
        },
      }),
    [],
  );

  return (
    <QueryClientProvider client={queryClient}>
      {gate === "open" ? (
        <AppShell />
      ) : gate === "sign-in" ? (
        <TeamGate
          onSignedIn={() => {
            queryClient.clear();
            setGate("open");
          }}
        />
      ) : gate === "token" ? (
        <TokenGate
          onUnlocked={(token) => {
            setToken(token);
            setGate("open");
          }}
        />
      ) : (
        <Loading label="Connecting…" />
      )}
      {/* Clear of the status bar: the bottom strip is the one place a
          person looks to confirm what a toast just claimed. */}
      <Toaster theme={theme.resolved} position="bottom-right" gap={6} offset={40} />
    </QueryClientProvider>
  );
}
