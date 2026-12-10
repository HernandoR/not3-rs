import type {
  DesktopPreviewColorScheme,
  PreviewViewportSetting,
  ScopedThreadRef,
} from "@t3tools/contracts";
import { useShallow } from "zustand/react/shallow";
import { useEffect, useRef, useState } from "react";

import { previewBridge } from "~/components/preview/previewBridge";
import {
  preventThumbButtonFocus,
  takeThumbButtonNavigation,
} from "~/components/preview/thumbButtons";
import { usePreviewBridge } from "~/components/preview/usePreviewBridge";
import { useThreadPreviewState } from "~/previewStateStore";
import { useClientSettingsHydrated } from "~/hooks/useSettings";
import { useViewportSize } from "~/hooks/useViewportSize";
import { cn, isMacPlatform } from "~/lib/utils";

import {
  browserSurfaceElementId,
  resolveBrowserSurfacePanelRect,
  useBrowserSurfaceStore,
} from "./browserSurfaceStore";
import { useActiveBrowserRecordingTabIds } from "./browserRecording";
import {
  browserViewportSettingKey,
  resolveBrowserViewportLayout,
  resolveBrowserViewportTransform,
  resolveFittedBrowserViewport,
  resolveHiddenBrowserViewportFitScale,
  resolveHiddenBrowserViewportSize,
} from "./browserViewportLayout";
import { BrowserDeviceToolbar } from "./BrowserDeviceToolbar";
import { BrowserViewportResizeHandles } from "./BrowserViewportResizeHandles";
import { acquireDesktopTab, type AcquiredDesktopTab, withDesktopTab } from "./desktopTabLifetime";
import { resolveHostedBrowserWebviewWrapperStyle } from "./hostedBrowserWebviewStyle";
import { resolveNativeWebviewBounds } from "./nativeWebviewBounds";
import { usePreviewWebviewConfig } from "./previewWebviewConfigState";
import { useBrowserLayoutZoomFactor } from "./useBrowserLayoutZoomFactor";
import { useBrowserViewportResize } from "./useBrowserViewportResize";

export function HostedBrowserWebview(props: {
  readonly threadRef: ScopedThreadRef;
  readonly tabId: string;
  readonly runtimeTabId: string;
  readonly initialUrl: string | null;
  readonly viewport: PreviewViewportSetting;
  readonly pictureInPicture: boolean;
  /** Fixed for the tab lifetime: the desktop picks the webview's data store when it makes it. */
  readonly profileId: string | undefined;
  readonly zoomFactor: number;
  readonly serverDriven?: boolean;
  readonly serverRendering?: {
    readonly colorScheme: DesktopPreviewColorScheme;
    readonly zoomFactor: number;
  };
}) {
  const {
    threadRef,
    tabId,
    runtimeTabId,
    initialUrl,
    viewport,
    pictureInPicture,
    zoomFactor,
    profileId,
    serverDriven = false,
    serverRendering,
  } = props;
  const clientSettingsHydrated = useClientSettingsHydrated();
  const config = usePreviewWebviewConfig(threadRef.environmentId, profileId);
  const [initialSrc] = useState(() => initialUrl ?? "about:blank");
  const tabLeaseRef = useRef<AcquiredDesktopTab | null>(null);
  const wrapperRef = useRef<HTMLDivElement | null>(null);
  const webviewRef = useRef<HTMLElement | null>(null);
  const [aspectRatioLocked, setAspectRatioLocked] = useState(false);
  const presentation = useBrowserSurfaceStore(
    useShallow((state) => {
      const current = state.byTabId[runtimeTabId];
      return {
        content: current?.content ?? null,
        cornerRadius: current?.cornerRadius ?? 0,
        fitSourceContent: current?.fitSourceContent ?? false,
        fittedSourceContent: current?.fittedSourceContent ?? null,
        rect: resolveBrowserSurfacePanelRect(state.byTabId, runtimeTabId),
        visible: current?.visible ?? false,
        zIndex: current?.zIndex ?? 30,
      };
    }),
  );
  const backgroundActivity = useBrowserSurfaceStore(
    (state) => (state.activityByTabId[runtimeTabId] ?? 0) > 0,
  );
  const recordingActive = useActiveBrowserRecordingTabIds().has(runtimeTabId);
  usePreviewBridge({ threadRef, tabId, runtimeTabId, serverDriven });
  const viewerSize = useThreadPreviewState(threadRef).desktopByTabId[tabId]?.viewerSize ?? null;

  const serverColorScheme = serverRendering?.colorScheme;
  const serverZoomFactor = serverRendering?.zoomFactor;

  // oxlint-disable-next-line t3code/no-unreasoned-state-sync -- leases the desktop preview tab for this webview and releases it on cleanup
  useEffect(() => {
    if (!clientSettingsHydrated) return;
    const lease = acquireDesktopTab(
      runtimeTabId,
      serverDriven ? { threadId: threadRef.threadId, tabId } : undefined,
      profileId,
    );
    tabLeaseRef.current = lease;
    return () => {
      if (tabLeaseRef.current === lease) tabLeaseRef.current = null;
      lease.release();
    };
    // oxlint-disable-next-line react/exhaustive-effect-dependencies -- The profile is fixed for the tab's lifetime.
  }, [clientSettingsHydrated, runtimeTabId, serverDriven, tabId, threadRef.threadId]);

  // oxlint-disable-next-line t3code/no-unreasoned-state-sync -- applies the server color scheme to the desktop preview tab through the desktop bridge
  useEffect(() => {
    const bridge = window.desktopBridge?.preview;
    if (!bridge || serverColorScheme === undefined) return;
    withDesktopTab(runtimeTabId, () => bridge.setColorScheme(runtimeTabId, serverColorScheme));
  }, [runtimeTabId, serverColorScheme]);
  // oxlint-disable-next-line t3code/no-unreasoned-state-sync -- applies the server zoom factor to the desktop preview tab through the desktop bridge
  useEffect(() => {
    const bridge = window.desktopBridge?.preview;
    if (!bridge || serverZoomFactor === undefined) return;
    withDesktopTab(runtimeTabId, () => bridge.setZoomFactor(runtimeTabId, serverZoomFactor));
  }, [runtimeTabId, serverZoomFactor]);

  const active = presentation.visible && presentation.rect !== null;
  const shown = active || pictureInPicture;

  const setWebviewRef = (node: HTMLElement | null) => {
    webviewRef.current = node;
  };

  // oxlint-disable-next-line t3code/no-unreasoned-state-sync -- loads the tab's first page once the desktop has made its webview
  useEffect(() => {
    const bridge = previewBridge;
    if (!clientSettingsHydrated || !bridge || initialSrc === "about:blank") return;
    withDesktopTab(runtimeTabId, () => bridge.navigate(runtimeTabId, initialSrc));
  }, [clientSettingsHydrated, initialSrc, runtimeTabId]);

  // oxlint-disable-next-line t3code/no-unreasoned-state-sync -- keeps the desktop's native webview over the visible part of this element, every frame while shown
  useEffect(() => {
    const bridge = previewBridge;
    if (!clientSettingsHydrated || !bridge) return;
    let frame = 0;
    let reported: string | null = null;
    const report = () => {
      const page = webviewRef.current;
      const panel = wrapperRef.current;
      const bounds =
        active && page && panel
          ? resolveNativeWebviewBounds(page.getBoundingClientRect(), panel.getBoundingClientRect())
          : null;
      const key = JSON.stringify(bounds);
      if (key !== reported) {
        reported = key;
        withDesktopTab(runtimeTabId, () => bridge.setBounds(runtimeTabId, bounds));
      }
      if (active) frame = window.requestAnimationFrame(report);
    };
    report();
    return () => {
      window.cancelAnimationFrame(frame);
      if (reported !== JSON.stringify(null)) {
        withDesktopTab(runtimeTabId, () => bridge.setBounds(runtimeTabId, null));
      }
    };
  }, [active, clientSettingsHydrated, runtimeTabId]);

  const lastRect = presentation.rect;
  const layoutZoomFactor = useBrowserLayoutZoomFactor(zoomFactor);
  const viewportWidth = viewport._tag === "fill" ? null : viewport.width;
  const viewportHeight = viewport._tag === "fill" ? null : viewport.height;
  const viewportAspectRatio =
    viewportWidth === null || viewportHeight === null ? null : viewportWidth / viewportHeight;
  const lockedAspectRatio =
    aspectRatioLocked && viewportAspectRatio !== null ? viewportAspectRatio : null;
  const handleAspectRatioChange = (aspectRatio: number | null) => {
    setAspectRatioLocked(aspectRatio !== null);
  };
  const content = presentation.content;
  const windowSize = useViewportSize();
  // A streamed viewer's size is a page size at zoom 1, as a server-rendered tab applies it.
  const watchedSize = shown || viewport._tag !== "fill" ? null : viewerSize;
  const { width: hiddenWidth, height: hiddenHeight } = watchedSize
    ? {
        width: (watchedSize.width / zoomFactor) * layoutZoomFactor,
        height: (watchedSize.height / zoomFactor) * layoutZoomFactor,
      }
    : resolveHiddenBrowserViewportSize({
        setting: viewport,
        zoomFactor: layoutZoomFactor,
        content,
        lastRect,
        windowSize,
      });
  // Build from primitives on each side of the resize hook to keep both objects cached.
  const containerSize =
    active && lastRect ? lastRect : { width: hiddenWidth, height: hiddenHeight };
  const deviceToolbarVisible = active && viewport._tag !== "fill" && !presentation.fitSourceContent;
  const {
    activeDrag,
    commitViewportChange,
    effectiveViewport,
    handleResizeKeyDown,
    handleResizePointerDown,
    layout: viewportLayout,
  } = useBrowserViewportResize({
    target: { threadRef, tabId, runtimeTabId },
    viewport,
    zoomFactor: layoutZoomFactor,
    containerSize,
    deviceToolbarVisible,
    aspectRatio: lockedAspectRatio,
  });
  const fittedSourceViewport =
    presentation.fitSourceContent && lastRect && !watchedSize
      ? resolveFittedBrowserViewport(viewport, presentation.fittedSourceContent, layoutZoomFactor)
      : null;
  const layout =
    fittedSourceViewport && lastRect
      ? resolveBrowserViewportLayout(lastRect, fittedSourceViewport, layoutZoomFactor)
      : viewportLayout;

  const syncContentPresentation = () => {
    const wrapper = wrapperRef.current;
    // The hidden fallback reads content back, so a viewer-sized layout would outlive the viewer.
    if (!wrapper || watchedSize) return;
    useBrowserSurfaceStore.getState().presentContent(runtimeTabId, {
      x: layout.viewportX,
      y: layout.viewportY,
      width: layout.viewportWidth,
      height: layout.viewportHeight,
      scale: layout.viewportScale,
      scrollLeft: wrapper.scrollLeft,
      scrollTop: wrapper.scrollTop,
    });
  };

  // oxlint-disable-next-line t3code/no-unreasoned-state-sync -- schedules a frame that publishes the webview layout and scroll to the browser surface store
  useEffect(() => {
    const frameId = window.requestAnimationFrame(syncContentPresentation);
    return () => window.cancelAnimationFrame(frameId);
  }, [syncContentPresentation]);

  // oxlint-disable-next-line t3code/no-unreasoned-state-sync -- scrolls the webview wrapper element to its origin for a new tab or viewport size
  useEffect(() => {
    const wrapper = wrapperRef.current;
    if (!wrapper) return;
    wrapper.scrollTo({ left: 0, top: 0 });
  }, [
    // oxlint-disable-next-line react/exhaustive-effect-dependencies -- A new tab or viewport size starts the canvas scrolled to its origin.
    runtimeTabId,
    viewport._tag,
    viewportHeight,
    viewportWidth,
  ]);

  // oxlint-disable-next-line t3code/no-unreasoned-state-sync -- Report the mounted webview's visibility to the desktop host.
  useEffect(() => {
    const bridge = window.desktopBridge?.preview;
    if (!clientSettingsHydrated || !bridge || !serverDriven) return;
    withDesktopTab(runtimeTabId, () => bridge.setShown(runtimeTabId, shown));
    return () => withDesktopTab(runtimeTabId, () => bridge.setShown(runtimeTabId, false));
  }, [clientSettingsHydrated, runtimeTabId, serverDriven, shown]);

  // Captures copy the guest's raster, which a scaled guest only keeps at full detail on request.
  const fullDetail = backgroundActivity || pictureInPicture || recordingActive;
  // oxlint-disable-next-line t3code/no-unreasoned-state-sync -- tells the desktop host once the guest is drawn at full detail, so its screenshot waits for that frame
  useEffect(() => {
    const bridge = window.desktopBridge?.preview;
    if (!clientSettingsHydrated || !bridge || !serverDriven || !fullDetail) return;
    let frame = requestAnimationFrame(() => {
      frame = requestAnimationFrame(() =>
        withDesktopTab(runtimeTabId, () => bridge.setCaptureDrawn(runtimeTabId, true)),
      );
    });
    return () => {
      cancelAnimationFrame(frame);
      withDesktopTab(runtimeTabId, () => bridge.setCaptureDrawn(runtimeTabId, false));
    };
  }, [clientSettingsHydrated, fullDetail, runtimeTabId, serverDriven]);

  if (!clientSettingsHydrated || !config) return null;

  // This fixed wrapper sits outside the right panel shell, so it takes thumb presses itself.
  const navigateThumb = (direction: "back" | "forward") => {
    if (direction === "back") void previewBridge?.goBack(runtimeTabId);
    else void previewBridge?.goForward(runtimeTabId);
  };

  const renderingActive = active || backgroundActivity || pictureInPicture || recordingActive;
  // Electron clips a guest's native surface at the window edge, so a hidden guest draws scaled to fit.
  const fitScale =
    active && lastRect
      ? 1
      : resolveHiddenBrowserViewportFitScale(
          { width: hiddenWidth, height: hiddenHeight },
          windowSize,
        );
  const viewportScale = layout.viewportScale * fitScale;
  const viewportTransform = resolveBrowserViewportTransform(viewportScale, fullDetail);
  const wrapperStyle = resolveHostedBrowserWebviewWrapperStyle({
    active,
    renderingActive,
    // Electron 43 can permanently blank a macOS webview after `visibility: hidden`.
    keepPaintableWhenInactive: isMacPlatform(navigator.platform),
    cornerRadius: presentation.cornerRadius,
    zIndex: presentation.zIndex,
    rect: lastRect,
    hiddenSize: { width: hiddenWidth, height: hiddenHeight },
  });

  return (
    <div
      ref={wrapperRef}
      id={browserSurfaceElementId(runtimeTabId)}
      className="fixed overflow-hidden bg-muted/35"
      style={{ ...wrapperStyle, overscrollBehavior: "contain" }}
      onScroll={syncContentPresentation}
      onMouseDown={preventThumbButtonFocus}
      onMouseUp={(event) => takeThumbButtonNavigation(event, navigateThumb)}
      data-preview-rendering={renderingActive ? "active" : "suspended"}
      data-preview-viewport={runtimeTabId}
    >
      <div className="relative" style={{ width: layout.canvasWidth, height: layout.canvasHeight }}>
        {deviceToolbarVisible && effectiveViewport._tag !== "fill" ? (
          <BrowserDeviceToolbar
            setting={effectiveViewport}
            width={Math.max(1, Math.round(active && lastRect ? lastRect.width : hiddenWidth))}
            aspectRatio={lockedAspectRatio}
            onAspectRatioChange={handleAspectRatioChange}
            onChange={commitViewportChange}
          />
        ) : null}
        <div
          className="absolute"
          style={{
            left: layout.viewportX * fitScale,
            top: layout.viewportY * fitScale,
            width: layout.viewportWidth * fitScale,
            height: layout.viewportHeight * fitScale,
            transformStyle: viewportTransform && fullDetail ? "preserve-3d" : undefined,
          }}
        >
          {/* Marks where the desktop draws the tab's native webview, which sits above the page. */}
          <webview
            ref={setWebviewRef}
            data-preview-tab={runtimeTabId}
            data-preview-server-tab={tabId}
            data-preview-viewport-mode={effectiveViewport._tag}
            data-preview-viewport-key={browserViewportSettingKey(effectiveViewport)}
            data-preview-css-width={
              fittedSourceViewport
                ? fittedSourceViewport.width
                : effectiveViewport._tag === "fill"
                  ? Math.max(1, Math.round(layout.viewportWidth / layoutZoomFactor))
                  : effectiveViewport.width
            }
            data-preview-css-height={
              fittedSourceViewport
                ? fittedSourceViewport.height
                : effectiveViewport._tag === "fill"
                  ? Math.max(1, Math.round(layout.viewportHeight / layoutZoomFactor))
                  : effectiveViewport.height
            }
            aria-hidden={active ? undefined : true}
            className={cn(
              "absolute top-0 left-0 flex overflow-hidden bg-white",
              active && !layout.fillsPanel && "ring-1 ring-border/70 shadow-sm",
            )}
            style={{
              width: layout.viewportWidth / layout.viewportScale,
              height: layout.viewportHeight / layout.viewportScale,
              transform: viewportTransform,
              transformOrigin: "top left",
            }}
          />
        </div>
        {active && effectiveViewport._tag !== "fill" && !fittedSourceViewport ? (
          <>
            <BrowserViewportResizeHandles
              layout={layout}
              activeDirection={activeDrag?.direction ?? null}
              onPointerDown={handleResizePointerDown}
              onKeyDown={handleResizeKeyDown}
            />
            {activeDrag ? (
              <div
                className="pointer-events-none absolute z-40 -translate-x-1/2 rounded-md border border-border/80 bg-background/95 px-2 py-1 text-2xs font-medium tabular-nums text-foreground shadow-md backdrop-blur-sm"
                style={{
                  left: layout.viewportX + layout.viewportWidth / 2,
                  top: layout.viewportY + 10,
                }}
                aria-hidden="true"
              >
                {activeDrag.width} × {activeDrag.height}
              </div>
            ) : null}
          </>
        ) : null}
      </div>
    </div>
  );
}
