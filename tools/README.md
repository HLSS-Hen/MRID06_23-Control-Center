# tools/ — 构建与验收脚本

日常开发只需要前两个；两个都从脚本自身位置推导项目根目录，任意工作目录下都能跑。

| 脚本 | 作用 | 依赖 |
|------|------|------|
| `build-ui.py` | 生成 `crates/jlc-gui/ui/index.html`（页面模板 + 内联 CSS） | 仅 Python |
| `build-icons.py` | 由 `icons/mechrevo-favicon.ico` 生成 `icon.png` / `icon.ico` / `tray*.png` | Pillow |
| `build-css.py` | 重新编译 `ui-src/tailwind.css`（**仅当页面新增 class 时**才需要） | Node + `@tailwindcss/cli` |
| `publish.py` | 把 `target/release` 的 exe 连同文档、清单发布到 `dist/` | 仅 Python |
| `check-ui.py` | 校验生成的页面：所有步进器的上下限可解析、数值解析/格式化不会出 NaN | Node |
| `shoot-gui.py` | 启动 `dist/蛟龙控制中心.exe` 并截图，用于真机验收 | Pillow |
| `relaunch-gui.py` | 提权停止 / 启动 GUI（清单要求管理员，普通用户杀不掉进程） | 仅 Python |
| `render-icon.py` | 把任意 HICON 或 exe 图标按指定像素画成 PNG，用于核对图标 | Pillow |

## 页面与样式的分工

```
crates/jlc-gui/ui-src/src.css        Tailwind 源（@theme token + 组件类）
crates/jlc-gui/ui-src/tailwind.css   编译产物（已入库，只含用到的 class）
crates/jlc-gui/ui/index.html         生成物（由 build-ui.py 写出，不要手改）
```

`build-ui.py` 只是把 `tailwind.css` 内联进 `<style>`，**不调用 Node**，所以改布局/文案/JS
时只需 `python tools/build-ui.py` 再重新构建 exe。

新增 Tailwind 工具类时：

```bash
cd crates/jlc-gui/ui-src && npm i -D @tailwindcss/cli   # 一次性
python tools/build-css.py                                # 重新生成 tailwind.css
python tools/build-ui.py
```

`src.css` 里的 `@source "../ui/index.html"` 决定扫描范围——Tailwind v4 只把页面里实际
用到的 class 编进产物。

## 重新构建并发布

```bash
cargo build --release -p jlc-gui
python tools/publish.py --relaunch      # --relaunch 会顺手停掉旧实例并启动新的
```

`publish.py` 负责拷 exe、拷 `docs/GUI.md`、写 `dist/BUILD.txt`（大小/SHA256/
构建时间/rustc/命名与图标说明）。若 `dist/` 里的 exe 正在运行，Windows 会锁住
映像，脚本会调 `relaunch-gui.py --kill` 提权停掉它再重试。

> 改了 `icons/` 里的图标后，`cargo build` 不一定重新嵌入 exe 资源（tauri-build 会缓存）。
> 可靠做法：`cargo clean -p jlc-gui` 后再构建。

## 图标：为什么窗口图标要自己设

窗口图标只有一个 HICON，但会被标题栏（16px）、任务栏与任务管理器（本机 200%
缩放下 32px）各画一次。若只提供 64px 那一层，GDI 缩小时会把 1px 的细线抽成
虚点——即任务管理器里的「花屏」。

`jlc-gui` 因此在窗口建好后按 DPI 从同一个 `icons/icon.ico` 取**原生层**再
`WM_SETICON`（见 `apply_window_icon`）。核对办法：

```bash
python tools/render-icon.py --exe "dist/蛟龙控制中心.exe" --size 16 --out target/exe16.png
python tools/render-icon.py --hicon 0x<WM_GETICON SMALL 返回值> --size 32 --out target/win32.png
```
