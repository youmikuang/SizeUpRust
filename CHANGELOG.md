# 版本提交记录

按版本列出对应的 Git 提交（同一版本内新的在前）。面向用户的更新内容记录在 VERSIONLOG.md，
由「关于」窗口和 GitHub Release 说明直接展示。

发版时在本文件顶部添加新版本标题并列出该版本包含的提交：

    git log --oneline <上一个标签>..HEAD

VERSIONLOG.md 只保留当前版本的更新内容（不写版本标题）。

## 0.1.8 — 2026-12-24

- 构建产物清理；托管 runner 证书信任校验

## 0.1.7 — 2026-12-24

- 正式版改用固定证书签名，更新后保留辅助功能授权；CI 改为 self-hosted 单任务双架构构建

## 0.1.6 — 2026-12-23

- 优化「软件更新」弹窗与「关于」窗口布局；release 0.1.6

## 0.1.5 — 2026-12-23

- 统一「软件更新」弹窗：检查时左右滑动进度条，下载时显示已下载 / 总大小进度条；移除 Classic 版；签名证书统一为 `SizeUp Rust Signing`；修复菜单点击后闪退及启动闪菜单
- 8cb8ba9 feat: 自动构建输出 arm64/intel 四个 DMG，Cask 使用 latest，检查更新显示下载进度；release 0.1.5

## 0.1.4 — 2026-12-23

- dda8aab feat: 检查更新直接下载安装并重启；统一 classic/标准版/测试版授权标识；release 0.1.4

## 0.1.3 — 2026-12-23

- 3b45180 feat: 重做动作高亮与菜单图标，修复偏好设置勾选、分区红线与托盘图标显示问题；release 0.1.3

## 0.1.2 — 2026-12-22

- e2910e5 feat: 未授权时提示并增加菜单授权入口，授权后隐藏；release 0.1.2

## 0.1.1 — 2026-12-22

- 1854daa fix: 检查更新改用发布页跳转地址，避开 GitHub 接口限流；自动检查仅在发现新版本时提示
- e667b88 feat: Release 说明与关于窗口展示 VERSIONLOG，安装窗口改用带背景图的布局，Classic 版更名为 SizeUpRust
- f6911f7 release: 0.1.1
- 749a2f8 docs: 添加 README
- 64685d7 ci: 为发布任务授予 contents 写权限，修复创建 Release 返回 403

## 0.1.0 — 2026-12-22

- 9d21039 feat: SizeUpRust 0.1.0 首个版本
- b1bfef1 Initial commit
