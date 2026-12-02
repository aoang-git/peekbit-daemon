import { useMemo, useState } from 'react';
import { createPortal } from 'react-dom';
import {
  Image as ImageIcon,
  ListVideo,
  Play,
  Plus,
  RefreshCw,
  RotateCcw,
  Shapes,
  Shuffle,
  Smile,
  Sparkles,
  X,
} from 'lucide-react';
import {
  AGENT_PLAYLIST_MAX,
  DEFAULT_BUILTIN_FACES,
  FACE_WIRE_AUTO,
  FACE_WIRE_RANDOM,
  customSlotIndexFromWireId,
  formatBuiltinFaceLabel,
  normalizeFaceWireId,
  renderSgpkSlotThumbnail,
} from '../lib/sgpkPreview';
import { previewHardwareFace } from '../services/daemonApi';
import type {
  HardwareFaceCatalogItemView,
  HardwareFaceResources,
  HardwareMediaSlotView,
} from '../types/daemon';

interface FacePlaylistEditorProps {
  title?: string;
  contextSubtitle?: string;
  emptyHint?: string;
  faceIds: number[];
  onChange: (nextIds: number[]) => void;
  deviceConnected: boolean;
  hwFaces: HardwareFaceResources | null;
  hwFacesLoading: boolean;
  onRefreshHwFaces: () => void;
  compact?: boolean;
}

/**
 * 可复用的可视化拖拽表情/图片播放列表 + 资源选择器弹窗（上位机保存，不写硬件 Flash）
 */
export function FacePlaylistEditor({
  title = '触发播放的表情 / 图片',
  contextSubtitle = '上位机保存 · 不写设备 Flash',
  emptyHint = '留空时仅保留当前画面，点击「+ 添加」可从设备已保存图片/GIF 或内置表情选取。',
  faceIds,
  onChange,
  deviceConnected,
  hwFaces,
  hwFacesLoading,
  onRefreshHwFaces,
  compact = false,
}: FacePlaylistEditorProps) {
  const [pickerOpen, setPickerOpen] = useState(false);
  const [plDragFrom, setPlDragFrom] = useState<number | null>(null);
  const [plDragOver, setPlDragOver] = useState<number | null>(null);
  const [previewPlayingId, setPreviewPlayingId] = useState<number | null>(null);

  const mediaSlotList = hwFaces?.mediaSlots ?? [];
  const mediaSlotMap = useMemo(() => {
    const map = new Map<number, { slot: HardwareMediaSlotView; thumbUrl: string | null }>();
    for (const slot of mediaSlotList) {
      map.set(slot.slotIndex, {
        slot,
        thumbUrl: renderSgpkSlotThumbnail(slot, hwFaces?.mediaCrc32c ?? null),
      });
    }
    return map;
  }, [mediaSlotList, hwFaces?.mediaCrc32c]);

  const builtinFaces: readonly HardwareFaceCatalogItemView[] = useMemo(() => {
    if (hwFaces && hwFaces.builtinFaces.length > 0) {
      return hwFaces.builtinFaces;
    }
    return DEFAULT_BUILTIN_FACES;
  }, [hwFaces]);

  const builtinFaceMap = useMemo(() => {
    const map = new Map<number, HardwareFaceCatalogItemView>();
    for (const item of builtinFaces) {
      map.set(item.wireId >>> 0, item);
    }
    return map;
  }, [builtinFaces]);

  const handlePreviewFace = async (wireId: number) => {
    if (!deviceConnected) return;
    setPreviewPlayingId(wireId >>> 0);
    try {
      await previewHardwareFace(wireId >>> 0, 8000);
    } catch {
      // ignore
    } finally {
      window.setTimeout(() => {
        setPreviewPlayingId((cur) => (cur === (wireId >>> 0) ? null : cur));
      }, 1000);
    }
  };

  const appendItem = (wireId: number) => {
    const prev = faceIds.map(normalizeFaceWireId);
    if (prev.length >= AGENT_PLAYLIST_MAX) return;
    onChange([...prev, normalizeFaceWireId(wireId)]);
  };

  const removeItem = (idx: number) => {
    const prev = faceIds.map(normalizeFaceWireId);
    onChange(prev.filter((_, i) => i !== idx));
  };

  const reorderItem = (fromIdx: number, toIdx: number) => {
    if (fromIdx === toIdx) return;
    const next = faceIds.map(normalizeFaceWireId);
    if (fromIdx < 0 || fromIdx >= next.length || toIdx < 0 || toIdx >= next.length) return;
    const [moved] = next.splice(fromIdx, 1);
    next.splice(toIdx, 0, moved);
    onChange(next);
  };

  const tileSize = compact ? 'h-[62px] w-[62px]' : 'h-[70px] w-[70px]';

  return (
    <div className="flex flex-col gap-2">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex flex-wrap items-center gap-1.5">
          <ListVideo className="h-3.5 w-3.5 text-[#ff5b1c]" />
          <span className="text-[12px] font-semibold text-slate-800">{title}</span>
          <span className="rounded-full bg-black/[0.06] px-2 py-0.5 font-mono-num text-[10.5px] text-slate-600">
            {faceIds.length}/{AGENT_PLAYLIST_MAX}
          </span>
        </div>

        <div className="flex items-center gap-1.5">
          {deviceConnected && (
            <button
              type="button"
              disabled={hwFacesLoading}
              onClick={onRefreshHwFaces}
              title="重新回读设备中保存的图片/GIF 与内置表情目录"
              className="mica-btn inline-flex cursor-pointer items-center gap-1 rounded-[7px] px-2 py-0.5 text-[11px] font-medium text-slate-700 disabled:opacity-50"
            >
              <RefreshCw className={`h-3 w-3 ${hwFacesLoading ? 'animate-spin' : ''}`} />
              刷新资源
            </button>
          )}
          {faceIds.length > 0 && (
            <button
              type="button"
              onClick={() => onChange([])}
              className="mica-btn inline-flex cursor-pointer items-center gap-1 rounded-[7px] px-2 py-0.5 text-[11px] font-medium text-slate-600 hover:text-slate-900"
            >
              <RotateCcw className="h-3 w-3" />
              清空
            </button>
          )}
        </div>
      </div>

      {/* 拖拽磁贴列表 */}
      <div className="flex flex-wrap items-center gap-2">
        {faceIds.map((rawId, idx) => {
          const u = normalizeFaceWireId(rawId);
          const isAuto = u === FACE_WIRE_AUTO;
          const isRandom = u === FACE_WIRE_RANDOM;
          const customSlotIdx = customSlotIndexFromWireId(u);
          const slotEntry = customSlotIdx !== null ? mediaSlotMap.get(customSlotIdx) : undefined;
          const builtinItem = builtinFaceMap.get(u);
          const isDragTarget = plDragOver === idx && plDragFrom !== null && plDragFrom !== idx;

          return (
            <div
              key={`${idx}-${u}`}
              draggable
              onDragStart={(e) => {
                setPlDragFrom(idx);
                e.dataTransfer.effectAllowed = 'move';
              }}
              onDragOver={(e) => {
                e.preventDefault();
                e.dataTransfer.dropEffect = 'move';
                if (plDragOver !== idx) setPlDragOver(idx);
              }}
              onDragLeave={() => {
                if (plDragOver === idx) setPlDragOver(null);
              }}
              onDrop={(e) => {
                e.preventDefault();
                if (plDragFrom !== null && plDragFrom !== idx) {
                  reorderItem(plDragFrom, idx);
                }
                setPlDragFrom(null);
                setPlDragOver(null);
              }}
              onDragEnd={() => {
                setPlDragFrom(null);
                setPlDragOver(null);
              }}
              className={`group relative flex ${tileSize} cursor-grab flex-col items-center justify-center overflow-hidden rounded-[10px] border transition active:cursor-grabbing ${
                isDragTarget
                  ? 'scale-105 border-[#ff5b1c] ring-2 ring-[#ff5b1c]/40'
                  : customSlotIdx !== null && slotEntry?.thumbUrl
                    ? 'border-slate-800/80 bg-[#0b0c0f]'
                    : customSlotIdx !== null
                      ? 'border-amber-400/70 bg-amber-50/80'
                      : 'border-black/10 bg-white/90 hover:border-black/20'
              } ${plDragFrom === idx ? 'opacity-45' : 'opacity-100'}`}
            >
              <span
                className={`pointer-events-none absolute left-1 top-1 z-10 rounded px-1 py-0.2 font-mono-num text-[9px] font-bold ${
                  customSlotIdx !== null && slotEntry?.thumbUrl
                    ? 'bg-black/65 text-white/90'
                    : 'bg-black/[0.06] text-slate-500'
                }`}
              >
                {String(idx + 1).padStart(2, '0')}
              </span>

              <button
                type="button"
                title="移除此项"
                onClick={(e) => {
                  e.stopPropagation();
                  removeItem(idx);
                }}
                className="absolute right-1 top-1 z-10 flex h-4 w-4 cursor-pointer items-center justify-center rounded-full bg-black/60 text-white opacity-80 transition hover:bg-red-500 hover:opacity-100"
              >
                <X className="h-2.5 w-2.5" />
              </button>

              {isAuto ? (
                <>
                  <Sparkles className="h-3.5 w-3.5 text-[#ff5b1c]" />
                  <span className="mt-0.5 text-[10.5px] font-bold text-slate-800">AUTO</span>
                </>
              ) : isRandom ? (
                <>
                  <Shuffle className="h-3.5 w-3.5 text-sky-500" />
                  <span className="mt-0.5 text-[10.5px] font-bold text-slate-800">随机</span>
                </>
              ) : customSlotIdx !== null ? (
                slotEntry?.thumbUrl ? (
                  <>
                    <img
                      src={slotEntry.thumbUrl}
                      alt={`槽位 #${customSlotIdx + 1}`}
                      draggable={false}
                      className="h-full w-full object-contain p-1"
                      style={{ imageRendering: 'pixelated' }}
                    />
                    <span className="pointer-events-none absolute inset-x-1 bottom-1 flex items-center justify-between rounded bg-black/70 px-1 py-0.2 font-mono-num text-[9px] font-bold text-white">
                      <span>#{String(customSlotIdx + 1).padStart(2, '0')}</span>
                      {slotEntry.slot.isGif && (
                        <span className="rounded bg-[#ff5b1c] px-1 text-[7.5px] leading-tight text-white">
                          GIF
                        </span>
                      )}
                    </span>
                  </>
                ) : (
                  <>
                    <ImageIcon className="h-3.5 w-3.5 text-amber-600" />
                    <span className="mt-0.5 font-mono-num text-[10.5px] font-bold text-amber-900">
                      #{String(customSlotIdx + 1).padStart(2, '0')}
                    </span>
                  </>
                )
              ) : (
                <>
                  {builtinItem?.kind === 'builtin-icon' ? (
                    <Shapes className="h-3.5 w-3.5 text-sky-500" />
                  ) : (
                    <Smile className="h-3.5 w-3.5 text-amber-500" />
                  )}
                  <span className="mt-0.5 max-w-[54px] truncate text-[10.5px] font-semibold text-slate-800">
                    {builtinItem
                      ? formatBuiltinFaceLabel(builtinItem.key)
                      : `0x${u.toString(16).toUpperCase()}`}
                  </span>
                </>
              )}
            </div>
          );
        })}

        {faceIds.length < AGENT_PLAYLIST_MAX && (
          <button
            type="button"
            onClick={() => setPickerOpen(true)}
            className={`flex ${tileSize} cursor-pointer flex-col items-center justify-center gap-0.5 rounded-[10px] border border-dashed border-black/20 bg-white/50 text-slate-500 transition hover:border-[#ff5b1c] hover:bg-[#ff5b1c]/[0.04] hover:text-[#ff5b1c]`}
          >
            <Plus className="h-4 w-4" />
            <span className="text-[10.5px] font-medium">添加</span>
          </button>
        )}
      </div>

      <span className="text-[11px] text-slate-400">
        {faceIds.length === 0
          ? emptyHint
          : '支持拖拽排序；按顺序循环播放，静态图约 1 秒切换，GIF 播完一轮。'}
      </span>

      {/* 资源选择弹窗 */}
      {pickerOpen &&
        createPortal(
          <div
            role="dialog"
            aria-modal="true"
            onClick={() => setPickerOpen(false)}
            className="fixed inset-0 z-50 flex items-center justify-center bg-black/35 p-4 backdrop-blur-[2px]"
          >
            <div
              onClick={(e) => e.stopPropagation()}
              className="flex max-h-[82vh] w-full max-w-[660px] flex-col overflow-hidden rounded-[16px] border border-black/10 bg-[#faf9f6] shadow-2xl"
            >
              <div className="flex items-center justify-between gap-3 border-b border-black/[0.07] bg-white/80 px-5 py-3.5">
                <div className="flex items-center gap-2.5">
                  <ListVideo className="h-4.5 w-4.5 text-[#ff5b1c]" />
                  <div>
                    <div className="text-[14px] font-semibold text-slate-900">
                      选择要追加的播放内容
                    </div>
                    <div className="text-[11px] text-slate-500">{contextSubtitle}</div>
                  </div>
                </div>
                <div className="flex items-center gap-2">
                  <span className="rounded-full bg-black/[0.06] px-2.5 py-0.5 font-mono-num text-[11px] font-medium text-slate-700">
                    已选 {faceIds.length} / {AGENT_PLAYLIST_MAX}
                  </span>
                  <button
                    type="button"
                    onClick={() => setPickerOpen(false)}
                    className="cursor-pointer rounded-lg p-1.5 text-slate-500 hover:bg-black/[0.06] hover:text-slate-800"
                  >
                    <X className="h-4 w-4" />
                  </button>
                </div>
              </div>

              <div className="flex flex-col gap-5 overflow-y-auto p-5">
                <div className="flex flex-col gap-2.5">
                  <div className="flex items-center justify-between gap-2">
                    <div className="flex items-center gap-1.5 text-[12.5px] font-semibold text-slate-800">
                      <ImageIcon className="h-3.5 w-3.5 text-[#ff5b1c]" />
                      <span>设备已保存的图片 / GIF</span>
                      <span className="font-mono-num text-[11px] font-normal text-slate-500">
                        {deviceConnected
                          ? `${mediaSlotList.length} / ${hwFaces?.mediaMaxSlots ?? 32} 槽`
                          : '未连接'}
                      </span>
                    </div>
                    {deviceConnected && (
                      <button
                        type="button"
                        disabled={hwFacesLoading}
                        onClick={onRefreshHwFaces}
                        className="mica-btn inline-flex cursor-pointer items-center gap-1 rounded-[7px] px-2 py-0.5 text-[11px] text-slate-600"
                      >
                        <RefreshCw
                          className={`h-3 w-3 ${hwFacesLoading ? 'animate-spin' : ''}`}
                        />
                        重新回读
                      </button>
                    )}
                  </div>

                  {!deviceConnected ? (
                    <div className="rounded-[10px] border border-dashed border-black/10 bg-white/60 px-4 py-4 text-center text-[12px] text-slate-500">
                      连接 PeekBit 设备后将自动回读硬件中已保存的图片与 GIF 槽位。
                    </div>
                  ) : mediaSlotList.length === 0 ? (
                    <div className="rounded-[10px] border border-dashed border-black/10 bg-white/60 px-4 py-4 text-center text-[12px] text-slate-500">
                      设备当前未写入自定义图片 / GIF（可前往 PeekBit Studio 上传后点击「重新回读」）。
                    </div>
                  ) : (
                    <div className="grid grid-cols-5 gap-2.5">
                      {mediaSlotList.map((slot) => {
                        const entry = mediaSlotMap.get(slot.slotIndex);
                        const disabled = faceIds.length >= AGENT_PLAYLIST_MAX;
                        return (
                          <div
                            key={slot.slotIndex}
                            role="button"
                            tabIndex={0}
                            onClick={() => {
                              if (!disabled) appendItem(slot.wireId);
                            }}
                            onKeyDown={(e) => {
                              if (!disabled && (e.key === 'Enter' || e.key === ' ')) {
                                e.preventDefault();
                                appendItem(slot.wireId);
                              }
                            }}
                            className={`group relative flex flex-col overflow-hidden rounded-[10px] border border-slate-800/80 bg-[#0b0c0f] transition ${
                              disabled
                                ? 'cursor-not-allowed opacity-50'
                                : 'cursor-pointer hover:border-[#ff5b1c] hover:ring-2 hover:ring-[#ff5b1c]/30'
                            }`}
                          >
                            <span className="absolute left-1.5 top-1.5 z-10 rounded bg-black/70 px-1 py-0.2 font-mono-num text-[9.5px] font-bold text-white/90">
                              #{String(slot.slotIndex + 1).padStart(2, '0')}
                            </span>
                            <button
                              type="button"
                              title="在实机上预览 8 秒"
                              onClick={(e) => {
                                e.stopPropagation();
                                void handlePreviewFace(slot.wireId);
                              }}
                              className={`absolute right-1.5 top-1.5 z-10 flex h-5 w-5 cursor-pointer items-center justify-center rounded-full bg-black/70 text-white transition hover:bg-[#ff5b1c] ${
                                previewPlayingId === (slot.wireId >>> 0)
                                  ? 'bg-[#ff5b1c]'
                                  : 'opacity-80 group-hover:opacity-100'
                              }`}
                            >
                              <Play className="h-2.5 w-2.5 fill-current" />
                            </button>
                            <div className="flex h-[74px] w-full items-center justify-center p-1.5">
                              {entry?.thumbUrl ? (
                                <img
                                  src={entry.thumbUrl}
                                  alt={`槽位 #${slot.slotIndex + 1}`}
                                  className="h-full w-full object-contain"
                                  style={{ imageRendering: 'pixelated' }}
                                />
                              ) : (
                                <ImageIcon className="h-5 w-5 text-slate-500" />
                              )}
                            </div>
                            <div className="flex items-center justify-between bg-black/60 px-2 py-1 text-[10px] text-slate-300">
                              <span className="font-mono-num">
                                {slot.isGif ? `${slot.frameCount}帧` : '静图'}
                              </span>
                              {slot.isGif && (
                                <span className="rounded bg-[#ff5b1c] px-1 text-[8.5px] font-bold text-white">
                                  GIF
                                </span>
                              )}
                            </div>
                          </div>
                        );
                      })}
                    </div>
                  )}
                </div>

                <div className="flex flex-col gap-2.5">
                  <div className="flex items-center justify-between gap-2">
                    <div className="flex items-center gap-1.5 text-[12.5px] font-semibold text-slate-800">
                      <Smile className="h-3.5 w-3.5 text-amber-500" />
                      <span>内置动态表情与图标</span>
                      <span className="font-mono-num text-[11px] font-normal text-slate-500">
                        ×{builtinFaces.length}
                      </span>
                    </div>
                    <span className="text-[11px] text-slate-400">
                      点击卡片追加 · 右上角 ▶ 实机预览
                    </span>
                  </div>
                  <div className="grid grid-cols-5 gap-2">
                    {builtinFaces.map((face) => {
                      const zh = formatBuiltinFaceLabel(face.key);
                      const isIcon = face.kind === 'builtin-icon';
                      const disabled = faceIds.length >= AGENT_PLAYLIST_MAX;
                      return (
                        <div
                          key={face.wireId}
                          role="button"
                          tabIndex={0}
                          onClick={() => {
                            if (!disabled) appendItem(face.wireId);
                          }}
                          onKeyDown={(e) => {
                            if (!disabled && (e.key === 'Enter' || e.key === ' ')) {
                              e.preventDefault();
                              appendItem(face.wireId);
                            }
                          }}
                          className={`group relative flex flex-col items-center justify-center gap-1 rounded-[10px] border border-black/[0.08] bg-white px-2 py-2.5 transition ${
                            disabled
                              ? 'cursor-not-allowed opacity-50'
                              : 'cursor-pointer hover:border-[#ff5b1c] hover:bg-[#ff5b1c]/[0.03]'
                          }`}
                        >
                          {deviceConnected && (
                            <button
                              type="button"
                              title={`在实机上预览「${zh}」`}
                              onClick={(e) => {
                                e.stopPropagation();
                                void handlePreviewFace(face.wireId);
                              }}
                              className={`absolute right-1.5 top-1.5 flex h-4.5 w-4.5 cursor-pointer items-center justify-center rounded-full bg-black/[0.06] text-slate-600 transition hover:bg-[#ff5b1c] hover:text-white ${
                                previewPlayingId === (face.wireId >>> 0)
                                  ? 'bg-[#ff5b1c] text-white'
                                  : 'opacity-70 group-hover:opacity-100'
                              }`}
                            >
                              <Play className="h-2.5 w-2.5 fill-current" />
                            </button>
                          )}
                          {isIcon ? (
                            <Shapes className="h-4 w-4 text-sky-500" />
                          ) : (
                            <Smile className="h-4 w-4 text-amber-500" />
                          )}
                          <span className="max-w-full truncate text-[12px] font-semibold text-slate-800">
                            {zh}
                          </span>
                          <span className="text-[10px] text-slate-400">
                            {isIcon ? '内置图标' : '内置表情'}
                          </span>
                        </div>
                      );
                    })}
                  </div>
                </div>

                <div className="flex flex-col gap-2">
                  <div className="flex items-center gap-1.5 text-[12.5px] font-semibold text-slate-800">
                    <Sparkles className="h-3.5 w-3.5 text-[#ff5b1c]" />
                    <span>特殊模式</span>
                  </div>
                  <div className="grid grid-cols-2 gap-2.5">
                    <button
                      type="button"
                      disabled={faceIds.length >= AGENT_PLAYLIST_MAX}
                      onClick={() => appendItem(FACE_WIRE_AUTO)}
                      className="flex cursor-pointer items-center gap-3 rounded-[10px] border border-black/[0.08] bg-white px-3.5 py-2.5 text-left transition hover:border-[#ff5b1c] disabled:cursor-not-allowed disabled:opacity-50"
                    >
                      <Sparkles className="h-4.5 w-4.5 shrink-0 text-[#ff5b1c]" />
                      <div>
                        <div className="text-[12.5px] font-semibold text-slate-800">AUTO</div>
                        <div className="text-[11px] text-slate-500">设备默认动画</div>
                      </div>
                    </button>
                    <button
                      type="button"
                      disabled={faceIds.length >= AGENT_PLAYLIST_MAX}
                      onClick={() => appendItem(FACE_WIRE_RANDOM)}
                      className="flex cursor-pointer items-center gap-3 rounded-[10px] border border-black/[0.08] bg-white px-3.5 py-2.5 text-left transition hover:border-[#ff5b1c] disabled:cursor-not-allowed disabled:opacity-50"
                    >
                      <Shuffle className="h-4.5 w-4.5 shrink-0 text-sky-500" />
                      <div>
                        <div className="text-[12.5px] font-semibold text-slate-800">随机内置</div>
                        <div className="text-[11px] text-slate-500">从内置表情随机挑选</div>
                      </div>
                    </button>
                  </div>
                </div>
              </div>
            </div>
          </div>,
          document.body,
        )}
    </div>
  );
}
