package com.parkjeongseop.wipi

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp

/** 机器翻译页里「本地模型」的说明、下载、删除。 */
@Composable
internal fun LocalModelSection() {
    val ctx = LocalContext.current
    val model = remember { LocalMtBridge.pickModel(ctx) }
    var installed by remember { mutableStateOf(LocalMtBridge.isInstalled(ctx)) }
    var busy by remember { mutableStateOf(false) }
    var progress by remember { mutableStateOf(-1f) }
    var msg by remember { mutableStateOf("") }
    val mb = model.approxBytes / 1_000_000

    Column {
        Text(
            tr(
                "纯 CPU 运行的轻量翻译模型（${model.label}，约 ${mb}MB），没有神经网络加速器也能用，完全离线、无限速。默认不启用：只有选了这一项才会加载，内存约占 1.5–2GB；90 秒没人用会自动卸载。速度取决于手机，实时翻译慢时建议用“预翻译”。",
                "A small CPU-only translation model (${model.label}, ~${mb}MB). Works without an NPU, fully offline. Off by default; uses ~1.5–2GB RAM while loaded and unloads after 90s idle. Pre-translation is recommended on slower phones.",
            ),
            modifier = Modifier.padding(16.dp, 8.dp),
        )
        if (!LocalMtNative.available) {
            Text(tr("这个安装包没有包含本地模型的运行库，本地模型不可用。", "This build has no local-model runtime."), modifier = Modifier.padding(16.dp, 8.dp))
            return@Column
        }
        if (!installed) {
            OutlinedButton(
                enabled = !busy,
                onClick = {
                    busy = true
                    msg = tr("正在下载…", "Downloading…")
                    Thread {
                        val err = LocalMtBridge.downloadBlocking(ctx) { d, t -> progress = if (t > 0) d.toFloat() / t else -1f }
                        android.os.Handler(android.os.Looper.getMainLooper()).post {
                            busy = false
                            installed = LocalMtBridge.isInstalled(ctx)
                            msg = if (err == null) tr("模型已就绪", "Model ready") else tr("下载失败：$err（可重试，会断点续传）", "Download failed: $err (retry resumes)")
                        }
                    }.start()
                },
                modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp),
            ) { Text(tr("下载模型（约 ${mb}MB，建议用 Wi-Fi）", "Download model (~${mb}MB, Wi-Fi recommended)")) }
            if (busy && progress in 0f..1f) LinearProgressIndicator(progress = { progress }, modifier = Modifier.fillMaxWidth().padding(16.dp, 8.dp))
            Text(
                tr("也可以手动把 ${model.file} 放进：${LocalMtBridge.modelFile(ctx).parent}", "Or place ${model.file} manually in: ${LocalMtBridge.modelFile(ctx).parent}"),
                modifier = Modifier.padding(16.dp, 4.dp),
            )
        } else {
            Text(tr("模型已下载。", "Model downloaded."), modifier = Modifier.padding(16.dp, 4.dp))
            OutlinedButton(
                onClick = { LocalMtBridge.delete(ctx); installed = false; msg = "" },
                modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp),
            ) { Text(tr("删除模型", "Delete model")) }
        }
        if (msg.isNotEmpty()) Text(msg, modifier = Modifier.padding(16.dp, 8.dp))
        Text(tr("模型：腾讯 Hy-MT（Apache-2.0）。", "Model: Tencent Hy-MT (Apache-2.0)."), modifier = Modifier.padding(16.dp, 0.dp))
    }
}
