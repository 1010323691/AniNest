import { useTranslation } from "react-i18next";
import type { TFunction } from "i18next";
import { cn } from "@/lib/utils";
import type { GroupSummary, GroupVersion, Release, Subscription } from "@/types/anime";

/** 选中的字幕组与版本 */
export interface GroupPick {
  group: string;
  version: string;
}

/** 集号列表写成「3、5、7–9」 */
export function formatEpisodes(list: number[]): string {
  const parts: string[] = [];
  for (let i = 0; i < list.length; i++) {
    let j = i;
    while (j + 1 < list.length && list[j + 1] === list[j]! + 1) j++;
    parts.push(j > i ? `${list[i]}–${list[j]}` : String(list[i]));
    i = j;
  }
  return parts.join("、");
}

export function subtitleLabel(t: TFunction, subtitle: string | null, format: Release["subFormat"]): string | null {
  const lang =
    subtitle === "zh-Hans"
      ? t("subscription.sub.hans")
      : subtitle === "zh-Hant"
        ? t("subscription.sub.hant")
        : subtitle === "zh-Hans+Hant"
          ? t("subscription.sub.both")
          : subtitle === "zh"
            ? t("subscription.sub.zh")
            : null;
  if (!lang) return t("subscription.sub.unknown");
  return format ? `${lang}${t(`subscription.sub.${format}`)}` : lang;
}

const RESOLUTION_LABEL: Record<string, string> = {
  "2160p": "4K",
  "1080p": "1080P",
  "720p": "720P",
};

/** 版本的清晰度与字幕，如「1080P · 简繁内封」 */
export function versionLabel(t: TFunction, v: Pick<GroupVersion, "resolution" | "subtitle" | "subFormat">): string {
  const res = v.resolution ? (RESOLUTION_LABEL[v.resolution] ?? v.resolution) : t("pickGroup.unknownResolution");
  return `${res} · ${subtitleLabel(t, v.subtitle, v.subFormat)}`;
}

/** 订阅当前指定的字幕组与版本，如「LoliHouse · 1080P · 简繁内封」；未指定时为 null */
export function pinLabel(t: TFunction, sub: Pick<Subscription, "groupName" | "pinnedVersion">): string | null {
  if (!sub.groupName) return null;
  const [resolution, subtitle, subFormat] = (sub.pinnedVersion ?? "").split("|");
  if (sub.pinnedVersion == null) return sub.groupName;
  return `${sub.groupName} · ${versionLabel(t, { resolution: resolution || null, subtitle: subtitle || null, subFormat: (subFormat || null) as Release["subFormat"] })}`;
}

/** 按字幕组分块列出各版本（清晰度 × 字幕 × 字幕形式）及已有集数，单选 */
export function GroupVersionList({
  groups,
  value,
  onChange,
  disabled,
}: {
  groups: GroupSummary[];
  value: GroupPick | null;
  onChange: (pick: GroupPick) => void;
  disabled?: boolean;
}) {
  const { t } = useTranslation();
  return (
    <div role="radiogroup" className="flex flex-col gap-3">
      {groups.map((g) => (
        <section key={g.name} className="rounded-lg border border-border bg-surface">
          <header className="flex items-center gap-2 border-b border-border px-3 py-2">
            <span className="min-w-0 flex-1 truncate text-[13.5px] font-medium mobile:text-[15px]">{g.name}</span>
            {g.tier === "a" && <span className="rounded bg-accent/15 px-1.5 py-0.5 text-[11px] font-medium text-accent">{t("subscription.tierA")}</span>}
            {g.latestEpisode != null && <span className="shrink-0 text-xs text-fg-subtle">{t("subscription.groupProgress", { n: g.latestEpisode })}</span>}
          </header>
          <ul className="flex flex-col p-1">
            {g.versions.map((v) => {
              const checked = value?.group === g.name && value.version === v.key;
              return (
                <li key={v.key}>
                  <button
                    type="button"
                    role="radio"
                    aria-checked={checked}
                    disabled={disabled}
                    onClick={() => onChange({ group: g.name, version: v.key })}
                    className={cn(
                      "flex w-full items-center gap-3 rounded-md px-2 py-2 text-left transition-colors hover:bg-surface-3 disabled:opacity-50 mobile:min-h-[52px]",
                      checked && "bg-accent/10 hover:bg-accent/15",
                    )}
                  >
                    <span className={cn("flex size-4 shrink-0 items-center justify-center rounded-full border mobile:size-5", checked ? "border-accent" : "border-border-strong")}>
                      {checked && <span className="size-2 rounded-full bg-accent" />}
                    </span>
                    <span className="min-w-0 flex-1">
                      <span className="block text-[13px] font-medium mobile:text-[15px]">{versionLabel(t, v)}</span>
                      <span className="block truncate text-xs text-fg-subtle mobile:mt-0.5 mobile:whitespace-normal mobile:text-fg-muted">
                        {[
                          v.episodes.length
                            ? t("pickGroup.episodes", {
                                list: formatEpisodes(v.episodes),
                              })
                            : t("pickGroup.noEpisodes"),
                          v.hasBatch ? t("pickGroup.batch") : null,
                          t("pickGroup.releases", { n: v.releaseCount }),
                        ]
                          .filter(Boolean)
                          .join(" · ")}
                      </span>
                    </span>
                  </button>
                </li>
              );
            })}
          </ul>
        </section>
      ))}
    </div>
  );
}
