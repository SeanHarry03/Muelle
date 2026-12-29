import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  type HdMascotInfo,
  hdMascotTexts,
  localizedPackName,
} from "./hd-mascots-i18n";

const DEFAULT_PACK_ID = "gemini";

// Frame indices returned by `list_hd_mascots`:
// 0 = neutral, 1 = sleep, 2 = happy, 3 = step, 4 = wave, 5 = love
const IDLE_CYCLE: readonly { frame: number; ms: number }[] = [
  { frame: 2, ms: 2200 },
  { frame: 0, ms: 1800 },
  { frame: 1, ms: 190 },
  { frame: 0, ms: 1500 },
  { frame: 3, ms: 420 },
  { frame: 0, ms: 420 },
  { frame: 4, ms: 700 },
  { frame: 5, ms: 1200 },
];

const ACTIVE_CYCLE: readonly { frame: number; ms: number }[] = [
  { frame: 2, ms: 900 },
  { frame: 4, ms: 520 },
  { frame: 2, ms: 520 },
  { frame: 5, ms: 1100 },
  { frame: 0, ms: 1200 },
  { frame: 1, ms: 180 },
  { frame: 0, ms: 1000 },
  { frame: 3, ms: 380 },
];

interface HdMascotPickerProps {
  language: string;
  active: boolean;
  selectedPack: string | null;
  enabled: boolean;
  onSelect: (packId: string) => void;
}

export function HdMascotPicker({
  language,
  active,
  selectedPack,
  enabled,
  onSelect,
}: HdMascotPickerProps) {
  const t = hdMascotTexts(language);
  const [packs, setPacks] = useState<HdMascotInfo[]>([]);
  const [importing, setImporting] = useState(false);
  const [removingId, setRemovingId] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const refreshPacks = useCallback(async () => {
    try {
      const loaded = await invoke<HdMascotInfo[]>("list_hd_mascots");
      setPacks(Array.isArray(loaded) ? loaded : []);
    } catch {
      // Ignore quietly in non-Tauri test environments or transient IPC failures.
    }
  }, []);

  useEffect(() => {
    let alive = true;
    invoke<HdMascotInfo[]>("list_hd_mascots")
      .then((loaded) => {
        if (alive && Array.isArray(loaded)) setPacks(loaded);
      })
      .catch(() => {});
    return () => {
      alive = false;
    };
  }, []);

  const currentPackId = active ? (selectedPack || DEFAULT_PACK_ID) : null;

  const handleImport = async () => {
    if (importing) return;
    setError(null);
    setImporting(true);
    try {
      const imported = await invoke<HdMascotInfo | null>("import_hd_mascot");
      if (imported) {
        await refreshPacks();
        onSelect(imported.id);
      }
    } catch (err) {
      const detail = typeof err === "string" && err.trim() ? ` (${err})` : "";
      setError(`${t.importError}${detail}`);
    } finally {
      setImporting(false);
    }
  };

  const handleRemove = async (packId: string) => {
    if (removingId) return;
    setError(null);
    setRemovingId(packId);
    try {
      await invoke<void>("remove_hd_mascot", { id: packId });
      await refreshPacks();
      if (currentPackId === packId) {
        onSelect(DEFAULT_PACK_ID);
      }
    } catch (err) {
      const detail = typeof err === "string" && err.trim() ? ` (${err})` : "";
      setError(`${t.removeError}${detail}`);
    } finally {
      setRemovingId(null);
    }
  };

  return (
    <div className="hd-mascots">
      <div className="hd-mascots-header">
        <span className="hd-mascots-title">{t.title}</span>
        <span className="hd-mascots-hint">{t.hint}</span>
      </div>
      <div className="hd-mascots-grid" role="radiogroup" aria-label={t.title}>
        {packs.map((pack, index) => {
          const isSelected = currentPackId === pack.id;
          const displayName = localizedPackName(pack, language);
          return (
            <HdMascotCard
              key={pack.id}
              pack={pack}
              index={index}
              displayName={displayName}
              badge={t.hdBadge}
              removeLabel={t.removeButton}
              removeAria={`${t.removeAria}: ${displayName}`}
              selected={isSelected}
              enabled={enabled}
              removing={removingId === pack.id}
              onSelect={() => onSelect(pack.id)}
              onRemove={() => void handleRemove(pack.id)}
            />
          );
        })}
        <div className="hd-mascot-card">
          <button
            type="button"
            className="hd-mascot-choice hd-mascot-import"
            disabled={importing}
            onClick={() => void handleImport()}
          >
            <span className="hd-mascot-import-stage" aria-hidden="true">
              <svg
                viewBox="0 0 24 24"
                width="30"
                height="30"
                fill="none"
                stroke="currentColor"
                strokeWidth="2"
                strokeLinecap="round"
              >
                <path d="M12 5v14M5 12h14" />
              </svg>
            </span>
            <span className="hd-mascot-label">
              {importing ? t.importing : t.importButton}
            </span>
          </button>
        </div>
      </div>
      {error ? (
        <p className="hd-mascots-error" role="alert">
          {error}
        </p>
      ) : null}
    </div>
  );
}

interface HdMascotCardProps {
  pack: HdMascotInfo;
  index: number;
  displayName: string;
  badge: string;
  removeLabel: string;
  removeAria: string;
  selected: boolean;
  enabled: boolean;
  removing: boolean;
  onSelect: () => void;
  onRemove: () => void;
}

function HdMascotCard({
  pack,
  index,
  displayName,
  badge,
  removeLabel,
  removeAria,
  selected,
  enabled,
  removing,
  onSelect,
  onRemove,
}: HdMascotCardProps) {
  const stageRef = useRef<HTMLSpanElement>(null);
  const [hovered, setHovered] = useState(false);
  const [visible, setVisible] = useState(false);
  const [reducedMotion, setReducedMotion] = useState(false);
  const [frameIndex, setFrameIndex] = useState(2);

  // Deduplicate frame data URIs so pre-mounted <img> layers swap with zero flicker.
  const uniqueFrames = useMemo(() => {
    const seen: string[] = [];
    for (const uri of pack.frames) {
      if (uri && !seen.includes(uri)) seen.push(uri);
    }
    return seen;
  }, [pack.frames]);

  useEffect(() => {
    if (typeof window === "undefined") return;
    const mq =
      typeof window.matchMedia === "function"
        ? window.matchMedia("(prefers-reduced-motion: reduce)")
        : null;
    if (mq) setReducedMotion(mq.matches);
    const onMotionChange = (event: MediaQueryListEvent) =>
      setReducedMotion(event.matches);
    mq?.addEventListener?.("change", onMotionChange);

    const node = stageRef.current;
    const observer =
      node && typeof IntersectionObserver === "function"
        ? new IntersectionObserver((entries) => {
            setVisible(
              entries.some(
                (entry) =>
                  entry.target === node &&
                  entry.isIntersecting &&
                  entry.intersectionRatio > 0,
              ),
            );
          })
        : null;
    if (observer && node) observer.observe(node);
    else setVisible(true);

    return () => {
      observer?.disconnect();
      mq?.removeEventListener?.("change", onMotionChange);
    };
  }, []);

  const animated = enabled && visible && !reducedMotion;
  const lively = hovered || selected;

  useEffect(() => {
    if (!animated) {
      setFrameIndex(2);
      return;
    }
    const sequence = lively ? ACTIVE_CYCLE : IDLE_CYCLE;
    let step = lively ? 0 : index % sequence.length;
    setFrameIndex(sequence[step].frame);

    let timer: number | undefined;
    let cancelled = false;
    const schedule = () => {
      const wait = sequence[step].ms;
      timer = window.setTimeout(() => {
        if (cancelled || document.hidden) return;
        step = (step + 1) % sequence.length;
        setFrameIndex(sequence[step].frame);
        schedule();
      }, wait);
    };
    schedule();

    const onVisibility = () => {
      if (document.hidden) {
        window.clearTimeout(timer);
      } else if (!cancelled) {
        window.clearTimeout(timer);
        schedule();
      }
    };
    document.addEventListener("visibilitychange", onVisibility);

    return () => {
      cancelled = true;
      window.clearTimeout(timer);
      document.removeEventListener("visibilitychange", onVisibility);
    };
  }, [animated, lively, index]);

  const activeUri =
    pack.frames[frameIndex] ?? pack.frames[2] ?? pack.frames[0] ?? "";

  return (
    <div
      className="hd-mascot-card"
      onMouseEnter={() => setHovered(true)}
      onMouseLeave={() => setHovered(false)}
    >
      <button
        type="button"
        role="radio"
        aria-checked={selected}
        className="hd-mascot-choice"
        onClick={onSelect}
      >
        <span
          ref={stageRef}
          className="hd-mascot-stage"
          style={pack.backdrop ? { background: pack.backdrop } : undefined}
          aria-hidden="true"
        >
          <span className="hd-mascot-badge">{badge}</span>
          <span className="hd-mascot-shadow" />
          <span className="hd-mascot-actor" data-animated={animated}>
            <span className="hd-mascot-sprite">
              {uniqueFrames.map((uri, uriIndex) => (
                <img
                  key={uriIndex}
                  src={uri}
                  alt=""
                  draggable={false}
                  className="hd-mascot-frame"
                  data-active={uri === activeUri}
                />
              ))}
            </span>
          </span>
        </span>
        <span className="hd-mascot-label">{displayName}</span>
        <span className="hd-mascot-check" aria-hidden="true">
          <svg viewBox="0 0 16 16" width="12" height="12">
            <path
              d="m4 8 2.5 2.5L12 5"
              fill="none"
              stroke="currentColor"
              strokeWidth="2"
              strokeLinecap="round"
              strokeLinejoin="round"
            />
          </svg>
        </span>
      </button>
      {!pack.builtin ? (
        <button
          type="button"
          className="hd-mascot-remove"
          aria-label={removeAria}
          title={removeLabel}
          disabled={removing}
          onClick={onRemove}
        >
          <svg
            viewBox="0 0 16 16"
            width="10"
            height="10"
            fill="none"
            stroke="currentColor"
            strokeWidth="2"
            strokeLinecap="round"
            aria-hidden="true"
          >
            <path d="M4 4l8 8M12 4l-8 8" />
          </svg>
        </button>
      ) : null}
    </div>
  );
}
