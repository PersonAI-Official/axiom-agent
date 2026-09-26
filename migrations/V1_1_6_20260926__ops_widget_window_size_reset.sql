-- 升版 V1_1_6（2026-09-26）：看板桌面窗口默认尺寸 340×260 → 560×420
-- （src-tauri/src/commands/widget.rs WIDGET_WINDOW_DEFAULT_*）。
-- 窗口宿主页会把开窗几何回写 DB（widget-host onMoved/onResized），已开过窗的看板
-- 持久化的是旧默认尺寸，清空后下次开窗按新默认创建；功能未发布、无用户自定义
-- 尺寸，全量清理幂等安全（窗口位置 win_x/win_y 保留，仅重置尺寸）。
UPDATE `ops_widget` SET `win_w` = NULL, `win_h` = NULL
WHERE `win_w` IS NOT NULL OR `win_h` IS NOT NULL;
