# wie 核心升级交接 (2026-12-21)
目标: App 的 wie 依赖从 ParkJeongseop/wie@2290ffff 升到 dlunch/wie v0.3.5。用户只用 GitHub Actions 构建, 请直接给可放入仓库的文件, 中文说明。

## 已完成 (未编译验证)
- patches035/01-text-hook.patch: text-hook 移植到 v0.3.5 (钩子移到 canvas/raster.rs 的 draw_text_sized; 补 String/Arc 引用; TextBoxComponent.delete)
- check035.yml: 放到 .github/workflows/, patches035/ 放仓库根目录, 手动运行, 看 check.log

## 待做 (按 build-apk.yml 的顺序移植 remaining/)
1. audio-duration-throttle, lwc-geometry, text-run, text-fit, audio-midi-fallback, text-wrap, text-clamp, text-fitrows
2. vas-unlock (冲突最多); null-page 可直接套
3. rust/Cargo.toml: 删除 wie_core_arm_portable (上游没有, 改用 wie-core-arm-native 或解释器); [patch.crates-io] 改成与 v0.3.5 根 Cargo.toml 一致
4. rust/wipi_core 适配新 API (cargo check 后逐项修)
5. 改 build-apk.yml 的克隆地址和补丁列表。全部通过前不要改, 保证旧版可构建

## 注意
- 后续补丁依赖前面的, 移植完一个再套下一个
- 另: MainActivity.kt 加过"内存超过550MB时退出游戏后重启进程"(闪退绕过, 未测试)

## 第二轮进度 (优先于上文"待做"第1-2项)
- 02-audio-duration-throttle: 完成。audio.rs 那一块上游已自带, 故意丢弃
- lwc-geometry: 不需要, 上游 Component 已实现尺寸读写 (仅看了 configure/getHeight)
- 03-null-page: 原样可套
- 下一个 text-run: wip-text-run/*.rej 是套不上的部分
  - canvas.rs 的逻辑要改到 canvas/raster.rs 的 draw_text_sized
  - graphics/primitives.rs 上游不存在, read_text_tail 需放到新位置
  - midp graphics.rs 需按新代码加 set_text_tail
- 之后: text-fit, audio-midi-fallback (上游已能解析 SMF, 可能大部分不需要), text-wrap, text-clamp, text-fitrows, vas-unlock
- 全部仍未编译验证

## 第三轮进度 (最新, 覆盖"下一个 text-run")
- 04-text-run: 完成 (wip-text-run 已删除)。primitives::read_text_tail 用 read_text(.., -1) 代替; 绘制在 framebuffer.draw 闭包里设置/清除 tail
- 01-04 可在干净的 v0.3.5 上依次套用, 未编译
- 下一个: text-fit, audio-midi-fallback, text-wrap, text-clamp, text-fitrows, vas-unlock
- 建议先跑 check035 修掉编译错误再继续

## 第四轮进度 (最新)
- 05-text-layout: text-fit, text-wrap, text-clamp, text-fitrows 已合并移植到 canvas/raster.rs (多行绘制按上游的 write_sample 循环重写; 部分 hunk 用 fuzz 套入, 编译时重点检查)
- 剩余: audio-midi-fallback (上游已能解析 SMF, 先确认是否还需要), vas-unlock, ARM 执行器替换, wipi_core 适配, build-apk.yml
- 01-05 可依次套在干净 v0.3.5 上, 全部未编译。下一步必须先跑 check035

- 第一次 check035: wie-backend 仅 1 个错误 (self.image_buffer), 已由 06-fix-width 修复; 其余 crate 尚未检查到。check035 现把 check.log 发到 Release (Artifacts 配额满)
- 01-06 上 wie-backend / wipi-c / core-arm / midp / wipi-java 全部 cargo check 通过 (用户实测)
- audio-midi-fallback: 上游已能解析 SMF, 暂不移植
- vas-unlock = 虚拟网络功能 (virtual_net), 不是 ARM 执行器; session.rs 调用了 wie_backend::VirtualNet, 移植或停用待定
- 当前 check035.yml 在 CI 里临时换用 wie-core-arm-native 并检查 App 本体
- 07-app-compat: GuestMemory/JavaHeap 接口和 VirtualNet 空实现, 仅为让 App 编译; 内存作弊/内存扫描翻译/虚拟网络在新核心上暂时无效
- app035.patch (放仓库根目录, 仅 CI 里套用): wipi_core 适配 v0.3.5 接口 (33 个错误); Volume 命令暂忽略, wake 为空实现; 待编译验证

## 第五轮进度
- 09-virtual-net: 虚拟网络(virtual_net)已移植, 替换 07 里的空实现; KTF/LGT/SKT 的 SendTo/RcvFrom 走读写
- 01-09 + app035.patch: 本机 (x86_64) cargo check -p wipi_android 通过; arm64 构建与真机运行未验证
