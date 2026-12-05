import { Download, RefreshCw, Sparkles, X } from 'lucide-react';
import type { DaemonUpdateInfo, DaemonUpdateProgressEvent } from '../types/daemon';

interface DaemonUpdateModalProps {
  open: boolean;
  currentVersion: string;
  checking: boolean;
  installing: boolean;
  info: DaemonUpdateInfo | null;
  progress: DaemonUpdateProgressEvent | null;
  error: string | null;
  onClose: () => void;
  onCheck: () => void;
  onInstall: () => void;
}

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
}

export function DaemonUpdateModal({
  open,
  currentVersion,
  checking,
  installing,
  info,
  progress,
  error,
  onClose,
  onCheck,
  onInstall,
}: DaemonUpdateModalProps) {
  if (!open) return null;

  const hasUpdate = Boolean(info?.hasUpdate);
  const percent = progress?.percent ?? null;

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/25 px-4 backdrop-blur-[2px]">
      <div className="w-full max-w-[420px] rounded-[16px] border border-black/[0.08] bg-white/95 p-5 shadow-2xl">
        <div className="flex items-start justify-between gap-3">
          <div className="flex items-center gap-2">
            <div className="flex h-8 w-8 items-center justify-center rounded-[10px] bg-[#ff5b1c]/12 text-[#ff5b1c]">
              <Sparkles className="h-4 w-4" />
            </div>
            <div>
              <h2 className="text-[14.5px] font-semibold text-slate-900">PeekBit Daemon 软件更新</h2>
              <p className="font-mono-num text-[11.5px] text-slate-500">当前版本 v{currentVersion}</p>
            </div>
          </div>
          {!installing && (
            <button
              type="button"
              onClick={onClose}
              className="flex h-7 w-7 cursor-pointer items-center justify-center rounded-lg text-slate-400 hover:bg-black/5 hover:text-slate-700"
              aria-label="关闭"
            >
              <X className="h-4 w-4" />
            </button>
          )}
        </div>

        <div className="mt-4 space-y-3">
          {checking && (
            <div className="flex items-center gap-2 rounded-[10px] bg-slate-50 px-3.5 py-3 text-[12.5px] text-slate-600">
              <RefreshCw className="h-3.5 w-3.5 animate-spin text-[#ff5b1c]" />
              正在连接更新服务器检查新版本…
            </div>
          )}

          {!checking && error && (
            <div className="rounded-[10px] border border-red-200/80 bg-red-50/80 px-3.5 py-2.5 text-[12px] text-red-700">
              {error}
            </div>
          )}

          {!checking && !error && info && !hasUpdate && (
            <div className="rounded-[10px] border border-emerald-200/70 bg-emerald-50/70 px-3.5 py-3 text-[12.5px] text-emerald-800">
              当前已是最新版本（v{info.currentVersion}）。
            </div>
          )}

          {!checking && !error && info && hasUpdate && (
            <div className="rounded-[12px] border border-[#ff5b1c]/20 bg-[#fff7f3] p-3.5">
              <div className="flex items-center justify-between gap-2">
                <span className="text-[13px] font-semibold text-slate-900">
                  发现新版本 v{info.latestVersion}
                </span>
                {info.pubDate && (
                  <span className="font-mono-num text-[11px] text-slate-500">
                    {info.pubDate.slice(0, 10)}
                  </span>
                )}
              </div>
              {info.notes && info.notes.trim().length > 0 && (
                <div className="mt-2 max-h-[140px] overflow-y-auto whitespace-pre-wrap rounded-[8px] bg-white/85 px-2.5 py-2 text-[12px] leading-relaxed text-slate-700">
                  {info.notes}
                </div>
              )}
            </div>
          )}

          {installing && progress && (
            <div className="space-y-1.5 rounded-[10px] border border-black/[0.06] bg-slate-50/90 p-3">
              <div className="flex items-center justify-between text-[12px] text-slate-700">
                <span>{progress.message}</span>
                {percent !== null && (
                  <span className="font-mono-num font-semibold text-[#ff5b1c]">{percent}%</span>
                )}
              </div>
              <div className="h-1.5 w-full overflow-hidden rounded-full bg-slate-200">
                <div
                  className="h-full rounded-full bg-[#ff5b1c] transition-all duration-150"
                  style={{ width: `${percent ?? 100}%` }}
                />
              </div>
              {progress.totalBytes ? (
                <div className="font-mono-num text-[11px] text-slate-500">
                  {formatBytes(progress.downloadedBytes)} / {formatBytes(progress.totalBytes)}
                </div>
              ) : null}
            </div>
          )}
        </div>

        <div className="mt-5 flex items-center justify-end gap-2">
          <button
            type="button"
            disabled={checking || installing}
            onClick={onCheck}
            className="mica-btn flex cursor-pointer items-center gap-1.5 rounded-[9px] px-3 py-1.5 text-[12px] font-medium text-slate-700 disabled:opacity-50"
          >
            <RefreshCw className={`h-3.5 w-3.5 ${checking ? 'animate-spin' : ''}`} />
            重新检查
          </button>
          {hasUpdate && (
            <button
              type="button"
              disabled={checking || installing}
              onClick={onInstall}
              className="flex cursor-pointer items-center gap-1.5 rounded-[9px] bg-[#ff5b1c] px-3.5 py-1.5 text-[12px] font-semibold text-white shadow-sm hover:bg-[#e84f14] disabled:opacity-50"
            >
              <Download className="h-3.5 w-3.5" />
              {installing ? '正在更新…' : '下载并安装'}
            </button>
          )}
        </div>
      </div>
    </div>
  );
}
