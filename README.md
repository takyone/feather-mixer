<p align="center">
  <img src="assets/FeatherMixer.png" width="128" height="128" alt="FeatherMixer icon" />
</p>

# FeatherMixer

仮想オーディオドライバ不要・待機時オーバーヘッドゼロの Rust 製 macOS アプリ別音量ミキサーです。  
macOS 14.2 以降の公式 **Core Audio Process Tap API** を利用し、常駐 HAL 仮想ドライバなしでアプリごとに `0%〜150%` の音量調整・ミュートができます。

## 特徴

- **仮想オーディオドライバ（HAL Plug-In）不要・root 権限不要**
- **ゼロオーバーヘッド設計**：
  - 音量が `100%`（非ミュート）のアプリには Tap を一切張らないため、普段の `coreaudiod` / CPU 追加負荷はゼロ（アイドル時 CPU `0.0%`）。
  - 音量を変更したアプリにだけオンデマンドで Process Tap + Private Aggregate Device を張り、ロックフリー＆ノーアロケーションのリアルタイム IOProc（スムージング＋100%超のソフトクリップ付き）で音量を調整します。
  - `100%` に戻すと即座に Tap を解放します。
- **モダンカード UI & Control Center 風カスタムスライダー**：
  - `100%` 位置にマグネットスナップ目盛り付き、**ダブルクリックで即 `100%` リセット**。
  - ヘッダーのステータスバッジ（`● 0% Overhead` / `● N Active Taps`）で稼働状況を一目で確認。
- **マルチプロセス／XPC アプリ自動統合**：Chrome / Safari / LINE / Electron などのサブプロセスも `.app` バンドル単位で 1 スライダーにグルーピング。
- **出力デバイス自動追従**：スピーカー ↔ イヤホン / AirPods の切り替えに自動で追従します。

## 動作要件

- macOS 14.2 (Sonoma) 以降（Apple Silicon / Intel）
- Rust toolchain (`cargo`) & Xcode Command Line Tools

## ビルド & インストール

```bash
make test
make install
open /Applications/FeatherMixer.app
```

> **初回権限について**  
> 初めてスライダーを動かした際、macOS から「システムオーディオ録音」の許可を求められます。音量を下げたアプリが無音になる場合は、**システム設定 > プライバシーとセキュリティ > 画面収録とシステムオーディオ録音** で `FeatherMixer` をオンにして再起動してください。

## Background Music からの移行メモ

```bash
sudo rm -rf "/Library/Audio/Plug-Ins/HAL/Background Music Device.driver"
sudo rm -f "/Library/LaunchDaemons/com.bearisdriving.BGM.XPCHelper.plist"
sudo killall coreaudiod
```

## 関連プロジェクト

- [feather-bar](https://github.com/takyone/feather-bar) — Rust 製超軽量 macOS 27 メニューバー整理ツール

## License

MIT
