import { useMemo, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { FolderInput, FolderOpen, RefreshCw } from "lucide-react";
import { Link } from "react-router";
import { useTranslation } from "react-i18next";
import { Page } from "@/components/page";
import { AnimeGrid, AnimeGridSkeleton } from "@/components/anime/anime-card";
import { Cover } from "@/components/anime/cover";
import { EmptyState } from "@/components/feedback/empty-state";
import { ErrorState } from "@/components/feedback/error-state";
import { Button } from "@/components/ui/button";
import { Progress } from "@/components/ui/progress";
import { SearchInput } from "@/components/ui/search-input";
import { formatBytes } from "@/lib/format";
import { chooseDirectory } from "@/components/directory-picker";
import { ipc } from "@/services/ipc";
import { isTauri } from "@/services/runtime";
import { queryKeys } from "@/services/queryClient";
import { toast } from "@/stores/toast";
import type { AppError } from "@/types/app";
import type { LibraryEntry, ScanReport } from "@/types/library";
import { ContinueWatching } from "./continue-watching";
import { SeasonCorrections } from "./season-corrections";

/** 有 Bangumi 条目的番在番剧详情页播放；未识别的本地番剧用单独的页面 */
export const libraryLink = (e: Pick<LibraryEntry, "animeId" | "title">) =>
  e.animeId != null ? `/anime/${e.animeId}` : `/library/item?${new URLSearchParams({ title: e.title })}`;

/** 检索用的归一化：全半角、大小写统一，去掉空白与标点 */
const normalize = (s: string) => s.normalize("NFKC").toLowerCase().replace(/[\s\p{P}\p{S}]+/gu, "");

export function LibraryPage() {
  const { t } = useTranslation();
  const qc = useQueryClient();
  const query = useQuery<LibraryEntry[], AppError>({ queryKey: queryKeys.library, queryFn: ipc.listLibrary });
  const [busy, setBusy] = useState(false);

  const done = (r: ScanReport | null) => {
    void qc.invalidateQueries({ queryKey: queryKeys.library });
    if (r) toast.success(t("library.scanDone", { added: r.added }), r.missing ? t("library.missing", { count: r.missing }) : undefined);
  };
  const scan = useMutation<ScanReport, AppError>({ mutationFn: ipc.scanLibrary, onSuccess: done, onError: (e) => toast.error(t("library.scanFailed"), e.message) });
  const importFolder = async () => {
    setBusy(true);
    try {
      const dir = await chooseDirectory(t("library.importTitle"));
      if (dir) done(await ipc.importFolder(dir));
    } catch (e) {
      toast.error(t("library.scanFailed"), (e as AppError).message);
    } finally {
      setBusy(false);
    }
  };
  const openFolder = () => ipc.openLocation("library").catch((e: AppError) => toast.error(t("common.errorTitle"), e.message));

  const entries = useMemo(() => query.data ?? [], [query.data]);
  const [keyword, setKeyword] = useState("");
  const shown = useMemo(() => {
    const k = normalize(keyword);
    return k ? entries.filter((e) => normalize(e.title).includes(k)) : entries;
  }, [entries, keyword]);

  return (
    <Page
      title={t("pages.library.title")}
      subtitle={entries.length ? t("library.count", { count: entries.length }) : t("pages.library.subtitle")}
      actions={
        <>
          <SeasonCorrections />
          {/* 网页版的文件在服务器上，浏览器里打不开本地目录 */}
          {isTauri && (
            <Button variant="ghost" onClick={() => void openFolder()}>
              <FolderOpen />
              {t("library.openFolder")}
            </Button>
          )}
          <Button variant="ghost" onClick={() => scan.mutate()} disabled={scan.isPending}>
            <RefreshCw className={scan.isPending ? "animate-spin" : undefined} />
            {t("library.rescan")}
          </Button>
          <Button variant="outline" onClick={() => void importFolder()} disabled={busy}>
            <FolderInput />
            {t("library.import")}
          </Button>
        </>
      }
    >
      {query.isPending ? (
        <AnimeGridSkeleton count={6} />
      ) : query.isError ? (
        <ErrorState message={query.error.message} onRetry={() => void query.refetch()} />
      ) : entries.length === 0 ? (
        <EmptyState
          illustration="library"
          title={t("pages.library.emptyTitle")}
          description={t("pages.library.emptyDesc")}
          action={
            <Button variant="outline" onClick={() => void importFolder()} disabled={busy}>
              <FolderInput />
              {t("library.import")}
            </Button>
          }
        />
      ) : (
        <div className="flex flex-col gap-10">
          <ContinueWatching entries={entries} />
          <section>
            <div className="mb-4 flex items-center justify-between gap-4">
              <h2 className="text-[15px] font-semibold">
                {t("library.all")}
                {keyword && <span className="ml-2 text-[13px] font-normal text-fg-subtle">{t("library.matched", { count: shown.length })}</span>}
              </h2>
              <SearchInput value={keyword} onChange={setKeyword} placeholder={t("library.searchPlaceholder")} className="w-64" />
            </div>
            {shown.length ? (
              <AnimeGrid>
                {shown.map((e) => (
                  <LibraryCard key={`${e.animeId ?? "t"}-${e.title}`} entry={e} />
                ))}
              </AnimeGrid>
            ) : (
              <p className="rounded-xl border border-dashed border-border-strong px-5 py-10 text-center text-[13px] text-fg-muted">{t("library.noMatch", { keyword })}</p>
            )}
          </section>
        </div>
      )}
    </Page>
  );
}

function LibraryCard({ entry }: { entry: LibraryEntry }) {
  const { t } = useTranslation();
  return (
    <Link to={libraryLink(entry)} className="group flex flex-col gap-2.5 rounded-lg outline-offset-4">
      <div className="relative">
        <Cover src={entry.cover} alt={entry.title} className="aspect-[2/3] rounded-lg shadow-card ring-1 ring-border transition-[transform,box-shadow] duration-200 ease-out group-hover:-translate-y-1 group-hover:shadow-pop" />
        {entry.watched > 0 && (
          <div className="absolute inset-x-2 bottom-2">
            <Progress value={entry.watched / entry.episodes} className="h-1 bg-black/40" />
          </div>
        )}
      </div>
      <div className="min-w-0 px-0.5">
        <h3 className="truncate text-[13.5px] leading-snug font-medium" title={entry.title}>{entry.title}</h3>
        <p className="mt-1 truncate text-xs text-fg-subtle">
          {t("library.episodes", { count: entry.episodes })} · {formatBytes(entry.totalSize)}
        </p>
      </div>
    </Link>
  );
}
