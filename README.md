<p align="center">
  <img src="data/icons/256.png" width="128" alt="simi logo">
</p>

# simi

由 Rust 编写的 Arch Linux 图形软件包管理器，极速，秒开，也可以直接打开下载的软件包和 AppImage。

![软件](data/screenshots/home.webp)

| 使用拼音搜索 | 安装软件 |
|:-:|:-:|
| ![使用拼音搜索](data/screenshots/search.webp) | ![安装软件](data/screenshots/install.webp) |
| **打开 deb** | **打开 AppImage** |
| ![打开 deb](data/screenshots/deb.webp) | ![打开 AppImage](data/screenshots/appimage.webp) |

## 命令行

```
simi [选项] [软件包]
```

- 不给软件包时，打开主窗口。软件包可以是 Arch 软件包、deb、rpm、AppImage 或 flatpakref 文件，也可以是 Flathub 网页上的安装链接。
- `-h`、`--help`：显示帮助。
- `-V`、`--version`：显示版本。

在终端里，可以使用 `pac` 搜索、安装和升级软件包，使用 `pacr` 卸载软件包，详细说明见 [pac/README.md](pac/README.md)。

## 语言

系统语言为中文时，界面显示中文，其他语言显示英文。单独改变 simi 的语言，用 `LANGUAGE` 启动，例如 `LANGUAGE=en simi`。

## AppImage

双击下载的 AppImage 可以安装，安装后的程序放在 `~/AppImages`，位置可以在设置里更改，已安装的留在原来的位置。

simi 安装的 AppImage 会出现在已安装列表里。卸载时，程序文件和选中的残留文件会移入回收站。不是由 simi 安装的 AppImage 不会列出，双击安装后即可管理。

## 配置文件

设置保存在 `~/.config/simi/config`，AI 供应商的密钥保存在 `~/.config/simi/keys`，只有你能读取。

下面几项只能在 `~/.config/simi/config` 里设置，每行一个：

```ini
# 软件列表隔多少小时更新一次，默认为 24
list-hours=6
# 不检查 -git 软件包的更新
check-git=0
```

## 许可证

[MIT](LICENSE)，以下内容除外：

- `pac/`：[GPL-3.0-or-later](pac/LICENSE)。
- `src/pinyin.txt`：来自 Unicode 的 Unihan 数据库，使用 [Unicode License V3](src/pinyin.LICENSE)。
- `data/apps/`：各软件的图标，属于各自的所有者，来源和许可证见 [data/apps/LICENSE](data/apps/LICENSE)。
