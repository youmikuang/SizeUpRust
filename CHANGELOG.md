# 版本提交记录 / Changelog

按版本列出对应的 Git 提交（同一版本内新的在前），每条提交中英双语对照。
面向用户的更新内容记录在 VERSIONLOG.md，由「关于」窗口和 GitHub Release 说明直接展示。

Each version lists its Git commits (newest first), with every entry shown in Chinese and English.
User-facing release notes live in VERSIONLOG.md, which feeds both the About window and GitHub Releases.

发版时在本文件顶部添加新版本标题并列出该版本包含的提交：

    git log --oneline <上一个标签>..HEAD

VERSIONLOG.md 只保留当前版本的更新内容（不写版本标题），分为「## 中文」和「## English」两个分节；
「关于」窗口按界面语言只展示对应分节，GitHub Release 说明展示完整双语内容。

## 0.1.12 — 2026-12-29

- 「关于」窗口更新内容改为中英双语同时显示，界面语言在前
  About window release notes now show both Chinese and English, interface language first

## 0.1.11 — 2026-12-29

- 修复更新包签名校验：`codesign -dv` 不输出 Authority，需 `-dvv`
  Fixed update signature verification: `codesign -dv` does not print Authority; `-dvv` is required

## 0.1.10 — 2026-12-29

- README / VERSIONLOG / CHANGELOG 改为双语版
  README / VERSIONLOG / CHANGELOG are now bilingual
- 36f0b09 docs: README / VERSIONLOG / CHANGELOG 改为双语版
  36f0b09 docs: make README / VERSIONLOG / CHANGELOG bilingual
- 33aa164 chore: 同步 Cargo.lock 版本号
  33aa164 chore: sync Cargo.lock version

## 0.1.9 — 2026-12-29

- 代码审查修复：窗口键截断、四分屏比例污染、主线程标记 UB、更新签名校验
  Code-review fixes: truncated window keys, quarter-split ratio pollution, main-thread marker UB, update signature verification
- 53e388c fix: 代码审查修复——窗口键截断、四分屏比例污染、主线程标记 UB、更新签名校验
  53e388c fix: code-review fixes — truncated window keys, quarter-split ratio pollution, main-thread marker UB, update signature verification
- 0ddcd5a release: 0.1.9

## 0.1.8 — 2026-12-24

- 构建产物清理；托管 runner 证书信任校验
  Build artifact cleanup; certificate trust verification for hosted runners
- bb0fbc7 ci: 构建上传后清理 self-hosted runner 工作目录残留产物
  bb0fbc7 ci: clean leftover artifacts from the self-hosted runner workspace after build upload
- 54232d8 release: 0.1.8

## 0.1.7 — 2026-12-24

- 正式版改用固定证书签名，更新后保留辅助功能授权；CI 改为 self-hosted 单任务双架构构建
  Release builds now use a fixed signing certificate so Accessibility permission survives updates; CI switched to a single self-hosted job building both architectures
- e074870 fix: 正式版改用固定证书签名构建，修复 CI 打包
  e074870 fix: build release with a fixed signing certificate, fix CI packaging

## 0.1.6 — 2026-12-23

- 优化「软件更新」弹窗与「关于」窗口布局；CI 改为 self-hosted runner 单任务构建
  Refined the Software Update dialog and About window layout; CI moved to a self-hosted runner with a single job
- 0fe9d49 feat: 优化软件更新弹窗与关于窗口布局
  0fe9d49 feat: refined Software Update dialog and About window layout
- 8b4cd2b docs: 补充签名证书生成脚本与说明
  8b4cd2b docs: document the signing certificate setup script
- caf4f01 ci: 单个 job 构建双架构并使用 self-hosted runner
  caf4f01 ci: build both architectures in a single job on a self-hosted runner
- 60db15a fix: 修复 release.yml heredoc 缩进导致的 YAML 语法错误
  60db15a fix: fix YAML syntax error caused by heredoc indentation in release.yml
- 286f940 fix(ci): 使用独立 npm 缓存避免 macos-alias 原生模块版本不匹配
  286f940 fix(ci): use a dedicated npm cache to avoid macos-alias native module version mismatch
- e0ecb12 ci: self-hosted runner 移除 actions/cache，避免 cleanup 卡住
  e0ecb12 ci: drop actions/cache on the self-hosted runner to prevent cleanup from hanging
- 58710af ci: 未配置 Secrets 时优先使用 self-hosted 本机钥匙串证书
  58710af ci: prefer the self-hosted machine's keychain certificate when Secrets are not configured
- 391db3a ci: 证书 Secrets 无效时回退使用本机钥匙串证书
  391db3a ci: fall back to the local keychain certificate when certificate Secrets are invalid

## 0.1.5 — 2026-12-23

- 统一「软件更新」弹窗：检查时左右滑动进度条，下载时显示已下载 / 总大小进度条；移除 Classic 版；签名证书统一为 `SizeUp Rust Signing`；修复菜单点击后闪退及启动闪菜单
  Unified the Software Update dialog: indeterminate progress while checking, downloaded/total progress while downloading; removed the Classic build; signing certificate unified as `SizeUp Rust Signing`; fixed crash on menu click and menu flash at launch
- 8cb8ba9 feat: 自动构建输出 arm64/intel 四个 DMG，Cask 使用 latest，检查更新显示下载进度
  8cb8ba9 feat: automated builds now produce four arm64/intel DMGs, Cask tracks latest, update check shows download progress

## 0.1.4 — 2026-12-23

- dda8aab feat: 检查更新直接下载安装并重启；统一 classic/标准版/测试版授权标识
  dda8aab feat: update check now downloads, installs and relaunches directly; unified authorization identifiers across classic/standard/test builds

## 0.1.3 — 2026-12-23

- 3b45180 feat: 重做动作高亮与菜单图标，修复偏好设置勾选、分区红线与托盘图标显示问题
  3b45180 feat: reworked action overlay and menu icons; fixed preference checkboxes, partition guide lines and tray icon rendering

## 0.1.2 — 2026-12-22

- e2910e5 feat: 未授权时提示并增加菜单授权入口，授权后隐藏
  e2910e5 feat: prompt when unauthorized and add a menu item to grant access; hidden once authorized

## 0.1.1 — 2026-12-22

- 1854daa fix: 检查更新改用发布页跳转地址，避开 GitHub 接口限流；自动检查仅在发现新版本时提示
  1854daa fix: update check uses the releases redirect URL to avoid GitHub API rate limits; auto-check only prompts when a new version is found
- e667b88 feat: Release 说明与关于窗口展示 VERSIONLOG，安装窗口改用带背景图的布局，Classic 版更名为 SizeUpRust
  e667b88 feat: Release notes and About window show VERSIONLOG; installer window uses a background-image layout; Classic build renamed to SizeUpRust
- f6911f7 release: 0.1.1
- 749a2f8 docs: 添加 README
  749a2f8 docs: add README
- 64685d7 ci: 为发布任务授予 contents 写权限，修复创建 Release 返回 403
  64685d7 ci: grant contents write permission to the release job, fixing 403 when creating the Release

## 0.1.0 — 2026-12-22

- 9d21039 feat: SizeUpRust 0.1.0 首个版本
  9d21039 feat: SizeUpRust 0.1.0, first release
- b1bfef1 Initial commit
