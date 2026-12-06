import { useRef, useState } from 'react';
import { AlertTriangle, Copy, Download, HardDriveDownload, RotateCcw, Upload, X } from 'lucide-react';
import {
  exportDaemonConfigJson,
  exportDaemonConfigToFile,
  importDaemonConfigJson,
  resetDaemonConfig,
} from '../services/daemonApi';
import type { DaemonConfig } from '../types/daemon';

interface ConfigBackupModalProps {
  open: boolean;
  onClose: () => void;
  onConfigReplaced: (next: DaemonConfig, reason?: 'import' | 'reset') => void;
}

export function ConfigBackupModal({
  open,
  onClose,
  onConfigReplaced,
}: ConfigBackupModalProps) {
  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const [busy, setBusy] = useState<'export' | 'copy' | 'import' | 'reset' | null>(null);
  const [confirmReset, setConfirmReset] = useState(false);
  const [feedback, setFeedback] = useState<{ text: string; isError?: boolean } | null>(null);

  if (!open) return null;

  const handleExport = async () => {
    setBusy('export');
    setFeedback(null);
    try {
      const savedPath = await exportDaemonConfigToFile();
      if (savedPath) {
        setFeedback({ text: `已导出配置到：${savedPath}` });
      }
    } catch (e) {
      setFeedback({ text: `导出失败: ${String(e)}`, isError: true });
    } finally {
      setBusy(null);
    }
  };

  const handleCopy = async () => {
    setBusy('copy');
    setFeedback(null);
    try {
      const json = await exportDaemonConfigJson();
      await navigator.clipboard.writeText(json);
      setFeedback({ text: '已复制当前配置到剪贴板' });
    } catch (e) {
      setFeedback({ text: `复制失败: ${String(e)}`, isError: true });
    } finally {
      setBusy(null);
    }
  };

  const handleFilePicked = async (file: File | null) => {
    if (!file) return;
    setBusy('import');
    setConfirmReset(false);
    setFeedback(null);
    try {
      const text = await file.text();
      const saved = await importDaemonConfigJson(text);
      onConfigReplaced(saved, 'import');
      setFeedback({ text: `已导入并应用配置：${file.name}` });
    } catch (e) {
      setFeedback({ text: `导入失败: ${String(e)}`, isError: true });
    } finally {
      setBusy(null);
      if (fileInputRef.current) {
        fileInputRef.current.value = '';
      }
    }
  };

  const handleReset = async () => {
    setBusy('reset');
    setConfirmReset(false);
    setFeedback(null);
    try {
      const saved = await resetDaemonConfig();
      onConfigReplaced(saved, 'reset');
      setFeedback({ text: '已恢复为默认配置' });
    } catch (e) {
      setFeedback({ text: `恢复默认失败: ${String(e)}`, isError: true });
    } finally {
      setBusy(null);
    }
  };

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/25 px-4 backdrop-blur-[2px]">
      <div className="w-full max-w-[430px] rounded-[16px] border border-black/[0.08] bg-white/95 p-5 shadow-2xl">
        <div className="flex items-start justify-between gap-3">
          <div className="flex items-center gap-2">
            <div className="flex h-8 w-8 items-center justify-center rounded-[10px] bg-slate-900/8 text-slate-800">
              <HardDriveDownload className="h-4 w-4" />
            </div>
            <div>
              <h2 className="text-[14.5px] font-semibold text-slate-900">配置备份与恢复</h2>
              <p className="text-[11.5px] text-slate-500">
                备份或恢复全部软件设置（含 AI 助手、标签、提醒与常规选项）
              </p>
            </div>
          </div>
          <button
            type="button"
            disabled={busy !== null}
            onClick={onClose}
            className="flex h-7 w-7 cursor-pointer items-center justify-center rounded-lg text-slate-400 hover:bg-black/5 hover:text-slate-700 disabled:opacity-50"
            aria-label="关闭"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <input
          ref={fileInputRef}
          type="file"
          accept=".json,application/json"
          className="hidden"
          onChange={(e) => void handleFilePicked(e.target.files?.[0] ?? null)}
        />

        <div className="mt-4 space-y-2.5">
          {/* 导出区 */}
          <div className="space-y-2.5 rounded-[12px] border border-black/[0.06] bg-slate-50/80 px-3.5 py-3">
            <div className="flex items-center justify-between gap-3">
              <div>
                <div className="text-[12.5px] font-semibold text-slate-800">导出当前配置</div>
                <div className="text-[11.5px] text-slate-500">保存为备份文件，方便迁移或恢复</div>
              </div>
              <div className="flex shrink-0 items-center gap-1.5">
                <button
                  type="button"
                  disabled={busy !== null}
                  onClick={() => void handleCopy()}
                  title="复制配置到剪贴板"
                  className="mica-btn flex cursor-pointer items-center gap-1 rounded-[8px] px-2.5 py-1.5 text-[11.5px] font-medium text-slate-700 disabled:opacity-50"
                >
                  <Copy className="h-3.5 w-3.5" />
                  复制
                </button>
                <button
                  type="button"
                  disabled={busy !== null}
                  onClick={() => void handleExport()}
                  className="flex cursor-pointer items-center gap-1 rounded-[8px] bg-[#ff5b1c] px-3 py-1.5 text-[11.5px] font-semibold text-white shadow-xs hover:bg-[#e84f14] disabled:opacity-50"
                >
                  <Download className="h-3.5 w-3.5" />
                  {busy === 'export' ? '导出中…' : '导出文件'}
                </button>
              </div>
            </div>
            <div className="flex items-start gap-2 rounded-[9px] border border-amber-300/80 bg-amber-50/95 px-2.5 py-2 text-[11.5px] leading-snug font-medium text-amber-800">
              <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0 text-amber-600" />
              <span>若配置了包含 API Key 的标签脚本，请妥善保管备份文件，切勿公开分享。</span>
            </div>
          </div>

          {/* 导入区 */}
          <div className="flex items-center justify-between gap-3 rounded-[12px] border border-black/[0.06] bg-slate-50/80 px-3.5 py-3">
            <div>
              <div className="text-[12.5px] font-semibold text-slate-800">导入配置备份</div>
              <div className="text-[11.5px] text-slate-500">选择备份文件，导入后立即生效</div>
            </div>
            <button
              type="button"
              disabled={busy !== null}
              onClick={() => fileInputRef.current?.click()}
              className="mica-btn flex shrink-0 cursor-pointer items-center gap-1 rounded-[8px] px-3 py-1.5 text-[11.5px] font-medium text-slate-800 disabled:opacity-50"
            >
              <Upload className="h-3.5 w-3.5" />
              {busy === 'import' ? '导入中…' : '选择文件'}
            </button>
          </div>

          {/* 恢复默认 */}
          <div className="flex items-center justify-between gap-3 rounded-[12px] border border-black/[0.06] bg-slate-50/80 px-3.5 py-3">
            <div>
              <div className="text-[12.5px] font-semibold text-slate-800">恢复默认配置</div>
              <div className="text-[11.5px] text-slate-500">恢复全部软件默认设置，不会清除设备内已保存的配置</div>
            </div>
            {!confirmReset ? (
              <button
                type="button"
                disabled={busy !== null}
                onClick={() => setConfirmReset(true)}
                className="mica-btn-danger flex shrink-0 cursor-pointer items-center gap-1 rounded-[8px] px-2.5 py-1.5 text-[11.5px] font-medium disabled:opacity-50"
              >
                <RotateCcw className="h-3.5 w-3.5" />
                重置
              </button>
            ) : (
              <div className="flex shrink-0 items-center gap-1">
                <button
                  type="button"
                  disabled={busy !== null}
                  onClick={() => void handleReset()}
                  className="cursor-pointer rounded-[8px] bg-red-600 px-2.5 py-1.5 text-[11.5px] font-semibold text-white hover:bg-red-700 disabled:opacity-50"
                >
                  {busy === 'reset' ? '重置中…' : '确认重置'}
                </button>
                <button
                  type="button"
                  disabled={busy !== null}
                  onClick={() => setConfirmReset(false)}
                  className="mica-btn cursor-pointer rounded-[8px] px-2 py-1.5 text-[11.5px] text-slate-600"
                >
                  取消
                </button>
              </div>
            )}
          </div>

          {feedback && (
            <div
              className={`rounded-[10px] px-3 py-2 text-[12px] ${
                feedback.isError
                  ? 'border border-red-200/80 bg-red-50/90 text-red-700'
                  : 'border border-emerald-200/80 bg-emerald-50/90 text-emerald-800'
              }`}
            >
              {feedback.text}
            </div>
          )}
        </div>
      </div>
    </div>
  );
}
