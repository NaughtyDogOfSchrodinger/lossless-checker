# lossless-checker

[English](./README.md)

一个检测**假无损**音频的启发式工具——从有损源（如 320k MP3）转码、再重新封装成 FLAC/ALAC 来冒充
无损的文件；以及**假 Hi-Res**——把 CD/有损素材上采样塞进 96/192 kHz 容器。可对单个文件给出判断，
也可对整个音乐库批量扫描、输出排好序的可疑清单。

- **严格只读**——只分析、只报告，绝不移动、改名或删除任何文件。
- **默认扫描使用纯 Rust，无需外部模型**——FLAC/ALAC/WAV/AIFF/CAF 走 symphonia;DSD（`.dsf`/`.dff`）走原生
  [`check-dsd`](#dsd-真伪检测-check-dsd) 子命令。
- **Hi-Res 感知**——可检测上采样、空高频段、以及频谱空洞。
- **可选本地模型**，可查看有损历史、采样空白及证据分歧。

## 原理

工具先按所选音轨的编码 ID 识别已知有损编码。对 PCM 和无损编码，
[Symphonia](https://github.com/pdeljanov/Symphonia) 将音频按块解码，各声道分别按 8,192 帧
做 Blackman-Harris 加窗 FFT，再对全曲所有完整窗口的声道功率求平均。这样能保留两声道中相位相反的高频。
不足一窗的样本留到下一块继续处理。文件末尾的残余样本只计入解码帧数，不参与频谱分析。
详见[反相测试和内存实测](benchmark/stream/README.md)。

**1. 高频截止（有损转码）。** 有损编码器在固定频率施加低通，留下一道**能量断崖**，其位置暴露原始码率：

| 来源              | 典型截止频率   |
|-------------------|----------------|
| 真无损            | ~19–23 kHz     |
| 256k 转码         | ~18–19 kHz     |
| 128k 转码         | ~16 kHz        |
| 更低码率          | ~12–15 kHz     |

截止定义为"能量仍在频谱自身**峰值** ~65 dB 以内的最高频率"（**峰值相对**阈值）。

**2. 疑似升频。** 采样率高于 48 kHz 时，工具检查截止频率和 26 kHz 以上最强能量相对频谱峰值的差值。
高频天然较弱的录音也可能触发告警，超声噪声则可能掩盖升频痕迹。仅凭这些测量无法确认有损转码或原生母带。

**3. 频谱空洞（仅供参考）。** AAC/Vorbis 转码可能在截止以下留下凹陷（notch）。工具会检测并报告，
但因其在真实音乐上易误报，**不影响判定**。

两个刻意的设计点：

- **峰值相对，而非底噪相对。** 以响亮的中频峰值（而不是近乎静音的频谱顶端）为基准，意味着即使
  这首歌本身高频就少，硬低通也会显出真正的断崖——管弦/人声类转码在底噪法里会被读成"满频"，
  峰值法能正确揪出。
- **分析整首。** 很多歌以安静的前奏开场，镲片/打击乐等高频要到后面才进来，只取开头会低估截止、
  造成误报。

## 安装

从[最新发布](https://github.com/NaughtyDogOfSchrodinger/lossless-checker/releases/latest)下载预编译的二进制即可，无需安装工具链。按平台选择对应文件：

| 平台                     | 文件                                                   |
|--------------------------|--------------------------------------------------------|
| macOS（Apple 芯片）      | `lossless-checker-<版本>-aarch64-apple-darwin.tar.gz`  |
| macOS（Intel）           | `lossless-checker-<版本>-x86_64-apple-darwin.tar.gz`   |
| Linux（多数发行版）      | `lossless-checker-<版本>-x86_64-unknown-linux-gnu.tar.gz` |
| Linux（静态 / musl）     | `lossless-checker-<版本>-x86_64-unknown-linux-musl.tar.gz` |
| Windows（x64）           | `lossless-checker-<版本>-x86_64-pc-windows-msvc.zip`   |

**macOS / Linux：**

```bash
tar xzf lossless-checker-*.tar.gz
cd lossless-checker-*/
./lossless-checker check "path/to/song.flac"
```

在 macOS 上，从网络下载的二进制会被 Gatekeeper 隔离。若提示*"无法打开，因为无法验证开发者"*，
执行一次以下命令清除隔离标记：

```bash
xattr -d com.apple.quarantine ./lossless-checker
```

想在任意目录运行，把它移到 `PATH` 上，例如 `sudo mv lossless-checker /usr/local/bin/`。

**Windows：**

解压后在 PowerShell 或 `cmd` 里运行 `lossless-checker.exe`：

```powershell
.\lossless-checker.exe check "path\to\song.flac"
```

若 SmartScreen 提示应用无法识别，点**更多信息 → 仍要运行**。

> `<版本>` 占位符对应发布标签，如 `v0.3.0`。下面[使用](#使用)示例里凡是写 `cargo run --release --`
> 的地方，都可替换成二进制路径（`./lossless-checker`）。

## 构建

若想从源码构建（需要 [Rust 工具链](https://rustup.rs/)）：

```bash
cargo build --release
# 可执行文件在 ./target/release/lossless-checker
```

## 使用

用 `lossless-checker --version` 查看当前版本。

- **`check`** —— PCM 假无损检测（FLAC/ALAC/WAV/…）。本节全部内容。
- **`check-dsd`** —— 原生 **DSD 真伪检测**（自解析 `.dsf`/`.dff`，零系统依赖）。见下文
  [DSD 真伪检测](#dsd-真伪检测-check-dsd)。
- **`export-spectrum`** 将单个 DSD 文件的频谱导出为 CSV。

### PCM 分析模式

| `check --mode` | 报告内容 | 依赖和格式 |
| --- | --- | --- |
| `fast`（默认） | 全曲 DSP 判定，可加 `--diagnostics` | 无需模型，JSON v2 |
| `deep` | DSP 与独立的有损历史判断 | 评分需本地 lossprint 1.1.0，JSON v3 |
| `forensic` | 在 deep 基础上补充时频特征、证据分歧，采用更保守的判断规则 | 同一可选模型，JSON v3 |

```sh
lossless-checker check ~/Music --mode fast
lossless-checker check song.flac --mode deep --json deep.json
lossless-checker check ~/Music --mode forensic --lossprint /path/to/lossprint --json review.json
```

如需模型评分，请单独安装可信的 [lossprint v1.1](https://github.com/maxdjohnson/lossprint/releases/tag/v1.1)，
将可执行文件放到 `PATH` 里，或用 `--lossprint` 指定路径。没有对应平台的上游安装包时可参照
[固定版本的构建说明](benchmark/lossprint/README.md#pinned-offline-build)。工具不会自动下载模型。
`--jobs` 控制 DSP 并发。DSP 完成后，模型使用单进程、单工作线程，每批最多 128 个文件。
在本次 macOS [实测](benchmark/modes/README.md)中，模型模式峰值内存约为 1 GiB。

模型只分析已成功解码的 44.1/48 kHz 单声道或双声道 FLAC、线性 PCM WAV/AIFF，且时长至少 2 秒。
对于 ALAC、高采样率 PCM 等不支持的输入，以及模型缺失、版本不符、推理失败等情况，保留 DSP 结果，
模型分数为空。即使命令正常退出，也应检查各曲目的模型状态和原因。DSD 仍使用独立命令。

### 读取有损历史与迁移 JSON

v3 在 `results[].evidence` 中分别报告 `history.decision`、`history.reason`、`model.status`、
`model.reason` 和 `model.score`。分数未经概率校准。`estimated_encoder` 和 `estimated_bitrate_kbps`
只是编码家族和码率估计，`aac` 无法确定具体编码器。模型的 `planned_windows` 和 `unsampled_ranges`
都按原采样率记录为 [起始帧, 帧数]。这些区间由固定版本的采样计划推算，实际覆盖可能有差异。
长曲目只抽取六段，采样间隙可能漏掉局部转码。

- `alert` 表示检出线索。deep 的分数线是 0.50，forensic 是 0.60，均含边界。
  局部阳性可以触发告警。`no_signal` 要求计划覆盖至少 90%，forensic 还要求分数不高于 0.20，
  且时频诊断没有阳性线索。
- `abstain` 表示缺少证据、分数临界、覆盖不足或证据冲突。`skipped` 表示处理状态不允许推理。
  `history_summary` 单独统计四种结果。
- `conflicts` 列出证据分歧。低截止与同一滤波造成的形态特征不会重复计分。
  `sample_rate_origin` 单列高频延伸告警和可选的升频边缘。`no_alert` 不能证明录音原生无损。
- v2 和 v3 的 `summary` 及 `results[].verdict` 始终反映 DSP 和处理状态。
  读取 v0.2.0 无版本号的 PCM 报告、v2 或 v3，可在源码目录运行
  `python3 examples/read_report.py scan.json`，在发布包目录运行 `python3 read_report.py scan.json`。
  每行输出一条 JSON，旧版报告中缺少的有损历史保留为空。

**单文件** —— 输出详细判断：

```bash
cargo run --release -- check "path/to/song.flac"
```

> 输出默认中文；加 `--lang en` 切换为英文。机器可读的 JSON 报告不受语言影响。

```
分析模式: fast
文件: song.flac
格式: FLAC
采样率: 48000 Hz
状态: ok  原因: -  有效帧数: 12582912
奈奎斯特频率: 24000 Hz
估计高频截止: 20795 Hz (86.6% of Nyquist)
频谱空洞: 无明显空洞

判断: ✅ 未触发截止告警，无法据此确认音源
```

下面的高采样率文件触发了高频延伸告警。

```
分析模式: fast
文件: fake96.flac
格式: FLAC
采样率: 96000 Hz
状态: ok  原因: -  有效帧数: 288000
奈奎斯特频率: 48000 Hz
估计高频截止: 24598 Hz (51.2% of Nyquist)
高频延伸(>26kHz): -114.3 dB (相对频谱峰值，越低代表高频越空)
频谱空洞: 无明显空洞

判断: 🔼 高频延伸有限，疑似升频，无法据此推断有损转码
```

**整库批量** —— 传一个目录即可递归、并行扫描，输出排好序的报告：

```bash
cargo run --release -- check ~/Music --report scan.txt --json scan.json
```

`--report`、`--json` 和 `export-spectrum` 的 CSV 输出都要使用**互不相同的新路径**。
如果目标文件或链接已存在，或者两份报告指向同一路径，命令将以非零状态退出。再次运行时请换一个新文件名。

文本报告在汇总和专辑复核之后，依次列出DSP 可疑文件、未触发截止告警的文件、未参与来源判定的文件和遍历失败路径。每个文件都有处理状态。

```
== DSP 与处理状态汇总 ==
  ✅ 无截止告警 (≥19 kHz)          2086
  ⚠️ 高频收窄 [16.8, 19) kHz     515
  🚩 高度可疑 (<16.8 kHz)        185
  🔼 疑似升频                   12
  已知有损编码  1
  证据不足  2
  解码不完整  1
  解码失败  0

== 专辑复核 ==
命中/可判定（占比，排除数）  * 可判定曲目少于 3
  Artist/Debut Album  (总计 12)
    相近截止 15960–16110 Hz 8/10 (80.0%, 排除 2)  低截止 8/10 (80.0%, 排除 2)  高频收窄 1/10 (10.0%, 排除 2)
    转码迹象 0/0* (—, 排除 12)  疑似升频 1/2* (50.0%, 排除 10)  已知有损编码 0
  ...

== DSP 可疑文件清单（🚩/🔼 在前，各按截止频率升序） ==
   12672 Hz  🚩  Some Artist - Album/03. track.flac  状态: ok  原因: -  有效帧数: 88200
   24598 Hz  🔼  Some Artist - Hi-Res Album/01. track.flac  状态: ok  原因: -  有效帧数: 288000
   17800 Hz  ⚠️  Other Artist - Album/05. track.flac  状态: ok  原因: -  有效帧数: 96000
   ...
```

### 可选诊断

```sh
cargo run --release -- check ~/Music --diagnostics --json details.json
```

双声道曲目分析成功后，JSON 的 `stereo.bands` 会给出各频段的声道相关性和 Mid/Side 功率占比。
双单声道、能量过弱或声像严重偏向一侧时会给出跳过原因。单声道和多声道文件省略此字段。

启用 `--diagnostics` 后，查看 `results[].diagnostics.lossy_history` 可了解截止形态、局部频谱纹理和
持续空洞。独立的 `upsampling` 字段记录 22.05、24、48 kHz 附近的升频边缘。信号不足时返回 null 和原因。
文本报告分别汇总两类线索，单曲判定保持不变。fast 模式的专辑转码迹象仅统计 `lossy_history.combined` 有明确结果的曲目。
详见[时频特征对照](benchmark/time_frequency/README.md)和[离线 AAC、MP3 实验](benchmark/codecs/README.md)。

### 专辑复核

目录扫描的文本报告与 JSON 的 `albums` 数组按同一顺序列出专辑。每项包含路径 `path` 和文件总数 `total`。
单个 PCM 文件的 `albums` 为空数组。专辑排序仅用于安排复核，不改变单曲判定。

- 以文件所在目录相对扫描根目录的完整路径区分专辑，`Artist/A`、`Artist/B` 和 `Other/A` 各自独立。
  最后一层目录若为 CD、Disc 或 Disk 加正整数，则归入上一级。忽略大小写，允许空格和前导零。
  例如 `A/CD1` 和 `A/Disc 02` 都归入 `A`。根目录下的多碟合为 `.`，直属散曲归入 `path: null`，列在末尾且不参与排名。
- 各类线索分别列出命中数 `matched`、可判定数 `eligible`、排除数 `excluded`（总数减去可判定数）和占比 `ratio`。
  可判定数为零时占比为 null。少于 3 首时标记 `limited: true`，文本中用星号提示。
  解码不完整、处理失败、证据不足和已知有损编码都排除在分母之外。当前有损编码另外计入 `known_lossy`。
- 采样率不超过 48 kHz 的有效 PCM 分别统计低截止 `low_cutoff`（suspect）和高频收窄 `narrowed`。
  在 suspect 曲目中，`same_cutoff` 统计截止频率跨度不超过 200 Hz 的最大一组，数量相同时优先取较低频段，
  `cutoff_range_hz` 给出上下界。`upsampled` 仅统计更高采样率的有效曲目。
  `transcode` 在 fast 未启用诊断时可判定数为零。deep 和 forensic 只计入 `alert` 和 `no_signal`，弃判与跳过均排除。
- 相近截止、转码迹象和疑似升频分别比较，取最优先的一项为专辑排序。优先显示有命中且可判定数至少为 3 首的线索，
  再按占比、命中数降序排列。并列时依次比较低截止数、收窄数和路径。同等条件下，8/10 相近截止排在 1/10 前面。

### 处理状态与 JSON v2 示例

`check` 的单文件和批量模式都支持 `--json`、`--report`。单文件报告以文件所在目录为根目录。
每个路径在 `summary` 中只计一次。只有 `status == "ok"` 的结果才有 `verdict` 和频谱指标，并可参与专辑排行。
`clean` 表示未发现异常，无法证明录音原生无损。

| 状态 | 含义 |
| --- | --- |
| `ok` | 解码完整且频谱证据可用，`reason` 为 null。 |
| `inconclusive` | 少于 8,192 帧、完整窗口内静音、频谱无效或目标频带不可观测。采样率 ≤48 kHz 时最高 FFT 频点应达到 19 kHz，更高采样率时应达到 28 kHz。因此 32 和 50 kHz 输入都无法判定。 |
| `known_lossy` | 当前音轨使用 AAC 等有损编码，跳过解码，`valid_frames` 为零。同为 M4A 容器的 ALAC 会进入 PCM 来源检测。 |
| `partial` / `error` | 读取、解码或完整性检查失败。前者已解出部分帧，后者未解出有效帧。详见 `reason` 和 `error`。 |

`valid_frames` 按每声道统计已解码的帧数，解码遇到首个坏包即停止。可获得可靠的采样帧数时会核对声明长度，
AIFF 直接读取 COMM。缺少可靠长度时，提前到达文件末尾可能与正常结束无法区分。
单文件 `partial` 或 `error` 在报告后以非零状态退出。批量模式在报告中保留单曲失败记录。
遍历失败单独列入 `traversal_errors`，不计入 `scanned`，命令以非零状态退出。

**从无版本号的报告迁移。** 先确认 `schema_version == 2`，再按 `status` 筛选后读取 `verdict`。
只检查是否缺少 `error` 会把跳过的文件也算进去。下面用 jq 筛选普通 PCM 的强告警。

```json
{
  "schema_version": 2,
  "mode": "fast",
  "root": "/music",
  "scanned": 3,
  "summary": { "clean": 0, "narrowed": 0, "suspect": 1, "upsampled": 0, "known_lossy": 1, "inconclusive": 1, "partial": 0, "error": 0 },
  "albums": [{
    "path": null,
    "total": 3,
    "known_lossy": 1,
    "low_cutoff": { "matched": 1, "eligible": 1, "excluded": 2, "ratio": 1.0, "limited": true },
    "same_cutoff": { "matched": 1, "eligible": 1, "excluded": 2, "ratio": 1.0, "limited": true },
    "cutoff_range_hz": [12672, 12672],
    "narrowed": { "matched": 0, "eligible": 1, "excluded": 2, "ratio": 0.0, "limited": true },
    "transcode": { "matched": 0, "eligible": 0, "excluded": 3, "ratio": null, "limited": true },
    "upsampled": { "matched": 0, "eligible": 0, "excluded": 3, "ratio": null, "limited": true }
  }],
  "results": [
    { "path": "track.flac", "status": "ok", "reason": null, "format_label": "FLAC", "sample_rate": 44100, "valid_frames": 88200, "expected_frames": 88200, "cutoff_hz": 12672.0, "ratio": 0.5747, "holes": 0, "verdict": "suspect" },
    { "path": "short.wav", "status": "inconclusive", "reason": "too_short", "format_label": "PCM_S16LE", "sample_rate": 44100, "valid_frames": 4096, "expected_frames": 4096 },
    { "path": "song.m4a", "status": "known_lossy", "reason": "lossy_codec", "format_label": "AAC", "sample_rate": 44100, "valid_frames": 0 }
  ],
  "traversal_errors": []
}
```

```bash
jq -r 'select(.schema_version == 2) | .results[] | select(.status == "ok" and .verdict == "suspect") | .path' scan.json
```

### 参数

| 参数           | 默认值                  | 说明 |
|----------------|-------------------------|------|
| `--mode` | `fast` | 选择 fast、deep 或 forensic。 |
| `--lossprint` | PATH 上的 `lossprint` | 用于 deep 或 forensic 的可信可执行文件。 |
| `--peak-db`    | `65`                    | 默认检测器的峰值相对阈值（低于频谱峰值多少 dB）。已校准，一般仅调试时覆盖。 |
| `--noise-floor`| 关                      | 改用旧的底噪检测法（配合 `--threshold`），保留用于对比。 |
| `--threshold`  | `10.0`                  | 底噪倍数——仅在 `--noise-floor` 时生效。 |
| `--report`     | stdout                  | 把文本报告写到此文件。 |
| `--diagnostics` | 关闭 | 分别报告实验性的有损历史与升频线索。 |
| `--json`       | —                       | 额外把 JSON 报告写到此文件。 |
| `--ext`        | `flac,wav,m4a,aif,aiff,caf,alac` | 目录扫描的扩展名过滤条件。按音轨识别编码。DSD 请用 `check-dsd`。 |
| `--jobs`       | CPU 核数                | 并行线程数。 |
| `--lang`       | `zh`                    | 日志与报告的语言：`zh`（中文，默认）或 `en`。JSON 报告不受影响。 |

### 判定区间

对 **CD 采样率**（≤ 48 kHz）的文件，判定基于**绝对截止频率（Hz）**，而非"占奈奎斯特的比例"。因为
有损编码器的低通截止是固定 Hz，与容器采样率无关。若用比例会冤枉 48 kHz 文件——它们的真实内容同样
只到 ~21–22 kHz，比例只有 ~88%，却被误判为可疑。

| 截止频率           | 判断 |
|--------------------|------|
| `≥ 19 kHz`         | ✅ 未触发截止告警，无法据此确认音源 |
| `[16.8, 19) kHz`    | ⚠️ 高频收窄，可能是高码率有损转码，建议人工复核 |
| `< 16.8 kHz`       | 🚩 明显断崖，高度疑似假无损 |

当采样率高于 48 kHz 时，截止频率低于 28 kHz 或高频延伸低于 −70 dB 就会触发
🔼 **疑似升频**，否则为 ✅ 未触发截止告警。

### 校准

在约 2786 个真实 FLAC **加上已知答案的回转假无损**（把真 FLAC 经 128k/320k MP3 转一圈再转回——
这就是码率已知的标准假无损）上调校：

- **peak-db（65）：** 从 45 扫到 75。太低会把真无损里高频本就弱的曲子也压垮；太高又让 128k 残留
  重新被读成满频。取 65 时，每个 128k 假无损都落在 **16.0–16.7 kHz**（被揪出），真无损则集中在
  **21–22 kHz**。
- **判定区间：** 真无损集中在 19–22 kHz；128k 回转刚好压在 16.8 kHz 以下，故以此为 🚩 线。

## DSD 真伪检测（`check-dsd`）

DSD（`.dsf`/`.dff`）独立成子命令——对 DSD 要问的不是"是否有损转码",而是
**"这是真 DSD 母带,还是 PCM/CD 洗成的 DSD?"**：

```bash
cargo run --release -- check-dsd ~/DSD --album-summary
cargo run --release -- check-dsd ~/DSD --album-summary --format json
```

`--album-summary` 在文本和 JSON 中使用相同的专辑分组与排序规则。多个输入以共同的上级目录为复核根目录，
重叠路径指向同一文件时只计一次。单曲报告保留输入路径的写法。DSD 单独汇总 `dsd_suspicious`，只将 Pass 和 Suspicious 纳入分母，排除不支持和解析失败的文件。

`check-dsd` **零系统依赖**。它自己解析 `.dsf`/`.dff` 容器，取出原始 1-bit 流，直接计算其全频段功率谱
（到 DSD 奈奎斯特，DSD64 约 1.41 MHz）。这暴露了转制者难以低成本伪造的物理指纹：**噪声整形**
——真 DSD 母带把 Sigma-Delta 量化噪声推向 50–100 kHz，频谱在那里显著上扬（正斜率）。由 PCM/有损
转制的假 DSD 缺这段上扬，且基带常残留 CD/有损截止。整条比特流流式处理，内存与文件大小解耦。

每个文件按三项指标判 **Pass** / **Suspicious** / **Unsupported**：噪声整形斜率（dB/oct）、超高频
能量占比（>50 kHz）、基带截止（只看 ≤24 kHz，故 DXD 工作流的 176 kHz 拐点不会被误判为 CD 墙）。
**斜率为主信号**,并门控对基带截止的解读:斜率确证真 SDM 时,基带截止视为母带自然滚降,只有
<16.5 kHz 的硬性低截才仍定罪——2020 年人声/原声母带滚降到 ~19 kHz **不会**被标记;只有当斜率平坦
时,中频段截止才作为 PCM/有损来源的佐证。

此外,**22.05 kHz 处的陡峭数字硬墙**(`cd_wall` flag)即便斜率达标也定罪:这是 CD→DSD 重调制后仍
残留的数字 ADC 指纹,与模拟母带的温和滚降不同。(实测中它揪出了一张 1993 年 CD 时代专辑——其 DSD
复刻带有专辑级的 22.05 kHz 硬墙;而 1977 年模拟母带 DSD 与 2020 年原生 DSD 都没有这种台阶。)

```
== 汇总 ==
  ✅ 通过        124
  🚩 可疑        8
  ⛔ 暂不支持    3
  ✖  解析失败    0
```

> **状态：** v1.0。解析 **DSF** 与 **DFF**（未压缩）；**DST 压缩**的 DSD 报 `Unsupported`。
> 阈值（`--min-slope 6.0`、`--min-hf-ratio 0.05`）是*起步*经验值——边界判定请先用
> 真/假/DXD 样本标定后再采信。运行 `check-dsd --help` 查看全部参数（`--fft-size`、`--slope-lo/-hi`、
> `--hf-threshold`、`--format json`、`-v`）。

> **性能：** 每一帧都做 FFT（不抽帧），但单文件内的 FFT 计算会**跨 CPU 核并行**,结果与单线程逐帧
> 完全一致（逐比特相同）。文件越大提速依旧保持,整库还会跨文件并行。现代多核机器上的单文件实测：
>
> | 速率 | 文件大小 | 单线程 | 并行 | 加速 |
> |------|---------|--------|------|------|
> | DSD64  | 186 MB | 3.3 s  | 0.87 s | 3.8× |
> | DSD256 | 894 MB | 12.6 s | 4.1 s  | 3.1× |

**导出频谱**用于画图（真假对比图，也是标定的依据）：

```bash
cargo run --release -- export-spectrum "track.dsf" -o track.csv   # 或 --channel 0
```

输出 `frequency_hz,power_db` 两列（默认写到 `<文件>.spectrum.csv`，所有声道混合）。喂给
gnuplot/matplotlib/Excel 即可：真 DSD 有基带、然后 50 kHz 以上陡峭的噪声整形上扬；PCM/有损转制的
假货超声区平坦（且基带常带 CD/有损截止）。

阈值与标定方法（含首个已验证的真 DSD 参照样本）见 [`docs/calibration.md`](docs/calibration.md)。

## 局限

这是**启发式判断**，不是铁证。下面的「320k 盲区」是最直观的例子——左为真无损，右为 320k MP3
转码，均为 48 kHz，用 Spek 看一眼：

| 真无损 | 320k MP3 转码 |
|--------|----------------|
| ![真无损频谱图——能量自然延伸到顶部](docs/images/spectrogram-genuine-lossless.png) | ![320k 转码频谱图——约 20 kHz 处有硬低通墙](docs/images/spectrogram-fake-320k.png) |

真无损的能量自然延伸到顶部；320k 转码在 **~20 kHz 处有一道硬低通墙**。人眼一眼就能看出这道墙，
但它正好落在大量真无损自然滚降的位置，截止频率指标无法区分，于是把这个假无损读成 ✅——这正是
为什么要对可疑文件用 Spek 亲眼核对。

完整的注意事项：

- **误报：** 古典、原声、人声、氛围、老录音本身高频能量就少，可能落到 ⚠️ 甚至 🚩；间奏
  (interlude)、skit、纯钢琴曲尤其常见。可结合整张专辑的规律安排人工复核。
- **漏报——高码率/透明编码是盲区。** 回转测试显示 128k 假无损能稳定揪出（~16.5 kHz），但截止断崖
  这套启发式只对施加「低且硬」低通的编码器有效，对下面这些无能为力：
  - **320k MP3**——截止在 ~20 kHz，和大量真无损的自然滚降重叠。
  - **高码率 AAC（256k+）**——软低通约 19–20 kHz，落在同一重叠区；AAC 在截止以下的凹陷虽会被
    *报告*（检测器 3），却从不参与判定——在自然空洞上误报太多。
  - **Opus**——全频带码率下根本没有低通墙，设计上就是透明的，没有断崖可找，每次都读成 ✅。

  任何基于截止频率的指标都无法把它们和真无损区分开。本工具揪的是明显的低码率假，不是透明的那种。
- **它假设输入不含主动对抗——断崖是可以被人为伪造的。** 这里的检测器都是被动的：只读编码器恰好留下的
  痕迹。有两类对抗手段能让它彻底失效：
  - **低通是可选的。** MP3/AAC 并不*强制*施加高频硬低通，有些编码器和设置会跳过。没有断崖可找，截止
    指标就无从读起，文件直接通过。
  - **断崖能被重新合成回去。** 谐波激励器 /「空气感（air effect）」处理会从残存的低频谐波**重新合成出
    高频**，把能量补回原来的低通之上。一个本来高频已经没了的 128k 文件，可以被处理得*看起来*又是全频带，
    从而读成 ✅。
  这两种都是 scene 圈里为了骗过自动质检（QCT）而真实使用的手法。本工具面向的是休闲场景——来源不明的曲库，
  里头的假货是偷懒转码，而非为击败检测器而特意处理过的文件。要对抗主动伪造，需要的是读取有损压缩所
  **破坏**的东西（而非它留下的东西）的检测器——瞬态精度与编码器帧结构（见 [ROADMAP.md](./ROADMAP.md)）
  ——这些在事后远比频谱难伪造。
- **Hi-Res 阈值同样是启发式。** 上采样检测假设真 Hi-Res 内容会延伸过 ~28 kHz；个别真品母带若本身
  就滚降到该频率以下（少见，多为老的模拟源）可能被读成 🔼。这些阈值目前是经过推理的默认值，待用
  带标注的 Hi-Res 样本集进一步校准。
- **DSD 走 [`check-dsd`](#dsd-真伪检测-check-dsd)**,不走 `check`——它直接对 1-bit 流做原生分析
  （无 ffmpeg、不转 PCM）。
- **性能：** 它会完整解码每一首，所以大库要跑几分钟（已用满所有 CPU 核）；单文件检查近乎瞬时。

它的价值在于**从大库里批量揪出高度可疑的文件**。对被标记的文件，建议用 [Spek](https://www.spek.cc/)
等工具看一眼频谱图再下最终结论。

这些局限的改进计划记录在 [ROADMAP.md](./ROADMAP.md)。

## 许可证

GPL-3.0 —— 见 [LICENSE](./LICENSE)。
