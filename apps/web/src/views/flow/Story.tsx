// The guided reading: the board's chapters, stepped or played.

import { useCallback, useEffect, useState } from "react";
import { ChevronLeft, ChevronRight, Pause, Play, X } from "lucide-react";
import { cn } from "../../lib/cn";
import { useViewOptions } from "../../lib/viewopts";
import { useFlowModel } from "./model";

const BEAT_MS = 3200;

/** The story bar: the chapters this board tells, stepped or played. Archify
 *  writes its chapters by hand; here they are derived, so they cannot go
 *  stale and a flow that nobody has shaped still has something to say. */
export function Story({ model }: { model: ReturnType<typeof useFlowModel> }) {
  const { flow: opts, setFlowChapter } = useViewOptions();
  const { chapters } = model;
  const [playing, setPlaying] = useState(false);
  const at = opts.chapter;

  const step = useCallback(
    (delta: -1 | 1) => {
      if (chapters.length === 0) return;
      const next = (at === null ? (delta === 1 ? 0 : chapters.length - 1) : at + delta);
      if (next < 0 || next >= chapters.length) {
        setPlaying(false);
        setFlowChapter(null);
        return;
      }
      setFlowChapter(next);
    },
    [at, chapters.length, setFlowChapter],
  );

  useEffect(() => {
    if (!playing) return;
    const timer = window.setTimeout(() => step(1), BEAT_MS);
    return () => window.clearTimeout(timer);
  }, [playing, at, step]);

  if (chapters.length === 0) return null;
  const current = at === null ? null : (chapters[at] ?? null);

  return (
    <div className="fstory">
      <button
        type="button"
        onClick={() => step(-1)}
        title="Previous beat"
        disabled={at === null}
      >
        <ChevronLeft className="i" aria-hidden />
      </button>
      <button
        type="button"
        className={cn(playing && "on")}
        onClick={() => {
          if (at === null) setFlowChapter(0);
          setPlaying((on) => !on);
        }}
        aria-pressed={playing}
        title={playing ? "Pause the story" : "Play the story"}
      >
        {playing ? <Pause className="i" aria-hidden /> : <Play className="i" aria-hidden />}
      </button>
      <button type="button" onClick={() => step(1)} title="Next beat">
        <ChevronRight className="i" aria-hidden />
      </button>
      <span className="fstory-copy">
        {current === null ? (
          <>
            <strong>{chapters.length} beats</strong>
            {model.data !== null && model.data.phases.length > 0
              ? "the phases this flow declares"
              : "the critical path, step by step"}
          </>
        ) : (
          <>
            <strong>{current.label}</strong>
            {current.note}
          </>
        )}
      </span>
      <span className="fstory-at mono">
        {at === null ? "—" : at + 1}/{chapters.length}
      </span>
      {at !== null ? (
        <button
          type="button"
          onClick={() => {
            setPlaying(false);
            setFlowChapter(null);
          }}
          title="Show the whole diagram again"
        >
          <X className="i" aria-hidden />
        </button>
      ) : null}
    </div>
  );
}
