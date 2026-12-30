package com.parkjeongseop.wipi

import android.content.Context

object WipiNative {
    init {
        System.loadLibrary("wipi_android")
    }

    private var initialized = false

    /** 앱 시작 시 1회 호출 — logcat 로깅 및 오디오(ndk-context) 초기화 */
    fun init(context: Context) {
        if (!initialized) {
            nativeInit(context.applicationContext)
            initialized = true
        }
    }

    private external fun nativeInit(context: Context)

    /**
     * 게임 로드 및 에뮬레이터 스레드 시작. 성공 시 true. soundfontPath가 빈 문자열이면 MIDI 무음.
     * screenMode: 0=자동(내장 표의 타이틀만 선언 크기), 1=선언 크기, 2=240×320.
     */
    external fun nativeStart(gameData: ByteArray, filename: String, dataDir: String, soundfontPath: String, screenMode: Int): Boolean

    /** 低内存模式（不做即时编译）。在 nativeStart 之前调用。 */
    external fun nativeSetLowMemory(enabled: Boolean)

    /** 최신 프레임을 ARGB int 배열로 복사. 새 프레임이 있었으면 true. */
    external fun nativeGetFrame(out: IntArray): Boolean

    external fun nativeKeyDown(key: String)

    external fun nativeKeyUp(key: String)

    /** 보류 중 오류 (없으면 null). outKind[0]: 0=로드 실패, 1=실행 중 오류. 반환값은 영어 진단 원문. */
    external fun nativeGetError(outKind: IntArray): String?

    external fun nativeStop()

    /** 게임의 보류 중 진동 요청. 있으면 true, out(길이 2)에 [durationMs, intensity 0~100]. */
    external fun nativePollVibrate(out: LongArray): Boolean

    /** 게임의 문자 입력 요청. 있으면 입력 창에 처음 채울 문자열, 없으면 null. 결과는 nativeAnswerTextInput으로. */
    external fun nativePollTextInput(): String?

    /** 문자 입력 결과 (null = 취소). 그때까지 요청한 게임 스레드가 기다린다. */
    external fun nativeAnswerTextInput(text: String?)

    /** 에뮬 일시정지/재개 (백그라운드 auto-pause — tick 루프가 얼어붙음) */
    external fun nativeSetPaused(paused: Boolean)

    /** 볼륨 (0.0~1.0, 0이면 음소거) — PCM(효과음)/MIDI(배경음악) 분리, 호스트 사운드 설정 */
    external fun nativeSetVolume(pcm: Float, midi: Float)

    /** 게임 속도 (퍼센트, 100 = 원래 속도). nativeStart 뒤에 호출. */
    external fun nativeSetSpeed(percent: Int)

    external fun nativeSetFrameLimit(fps: Int)

    /** 游戏福利离线化（虚拟联网 / 增值服务总开关） */
    external fun nativeSetVnetEnabled(enabled: Boolean)

    // 메모리 치트 — ARM 코어로 도는 타이틀(KTF·LGT)만 지원. 모두 에뮬레이터 스레드의 응답을 기다리므로
    // (일시정지 중 최대 50ms, 검색은 더 길 수 있음) 메인 스레드에서 부르지 말 것.
    // 주소·값은 u32 비트 패턴을 Int로 주고받는다.

    /** 실행 중인 타이틀이 메모리 치트를 지원하는지 */
    external fun nativeCheatSupported(): Boolean

    /** 값 검색 (width 1·2·4바이트, 0 = 자동). refine이면 직전 후보를 좁힌다. 일치 수, 미지원이면 -1. */
    external fun nativeCheatSearch(value: Int, width: Int, refine: Boolean): Long

    /** 검색 후보 앞쪽 limit개. 후보마다 두 원소: (상위 32비트 = 주소, 하위 32비트 = 현재 값), 폭(바이트). */
    external fun nativeCheatResults(limit: Int): LongArray?

    /** 주소의 현재 값 (0..=0xFFFFFFFF), 읽을 수 없으면 -1 */
    external fun nativeCheatRead(address: Int, width: Int): Long

    /** 주소에 값을 한 번 쓴다 */
    external fun nativeCheatWrite(address: Int, width: Int, value: Int): Boolean

    /** 값을 쓰고 nativeCheatUnfreeze까지 고정한다 (매 tick 다시 씀) */
    external fun nativeCheatFreeze(address: Int, width: Int, value: Int): Boolean

    external fun nativeCheatUnfreeze(address: Int)

    /** 启用/更新/关闭外部预设作弊脚本。返回 ok:... / off / miss:... / err:... / unsupported */
    external fun nativeCheatSetPreset(id: String, script: String, enabled: Boolean): String

    /** 单次执行外部预设作弊脚本。返回 ok:... / miss:... / err:... / unsupported */
    external fun nativeCheatRunPreset(script: String): String

    /** 关闭所有预设作弊 */
    external fun nativeCheatClearPresets()

    /** 직전 1초 동안 에뮬레이터 스레드가 게임을 실행한 비율(0~100). 100에 가까우면 기기 성능이 한계 */
    external fun nativeCpuLoad(): Int

    /** 게임이 종료를 요청했는지 폴링. true면 nativeStop 후 라이브러리로 복귀. */
    external fun nativePollExit(): Boolean

    /** 게임 패키지에서 표지 아이콘 PNG 추출 (없으면 null) */
    external fun nativeGameIcon(gameData: ByteArray): ByteArray?

    /** 게임이 선언한 화면 크기 ((너비 shl 16) or 높이). 선언이 없거나 240×320이면 0 — 화면 크기 설정을 보일지 판단용. */
    external fun nativeGameScreen(gameData: ByteArray): Int

    /** 게임 패키지에서 게임명 raw 바이트(EUC-KR) 추출 (없으면 null) */
    external fun nativeGameName(gameData: ByteArray): ByteArray?

    // ── 번역 (wipi_translate) ──

    /** 게임 시작 직후 호출. cfgJson = TranslationPrefs.configJson(). 번역·원문 기록 훅을 단다. */
    external fun nativeTranslateStart(dataDir: String, cfgJson: String): Boolean

    /** 게임의 원문 파일(source.txt)을 현재 설정(기계/AI)으로 통째 번역. 블로킹 — 백그라운드 스레드에서. "ok:N" | "error:..." */
    external fun nativeTranslateSource(dataDir: String, cfgJson: String): String

    /** [완료, 전체] 문장 수 */
    external fun nativeTranslateProgress(): LongArray

    external fun nativeTranslateCancel()

    /** [기록된 원문 수, 번역된 수] */
    external fun nativeTranslateStats(dataDir: String, target: String): LongArray

    /** 번역 저장소 → translated.<언어>.txt (원문과 줄 번호 동일). "ok:번역/전체" | "error:..." */
    external fun nativeTranslateExport(dataDir: String, target: String): String
    /** 翻译诊断报告：译文库条目数 + 游戏画出的文字是否命中（游戏结束后仍可取到最后一局的） */
    external fun nativePollEngineTrouble(): String?

    external fun nativeTranslateDiag(): String

    /** 音频诊断报告（最后一局的）：输出流配置、流错误、游戏放过的序列、渲染速度和电平 */
    external fun nativeAudioDiag(): String

    /** 「测试声音」：不经过游戏，直接放三声哔。立即返回 "started"，后台播放约 1.6 秒 */
    external fun nativeTestSound(): String

    /** 「导出翻译（排错）」：译文库 + 可疑条目 + 最近一局的翻译诊断 → outPath。"ok:条数" | "error:..." */
    external fun nativeExportDebug(dataDir: String, target: String, outPath: String): String

    /** 「导出翻译」：与导出原文同编号的 `0.0001=译文` 文件。"ok:有译文行数/编号总数" | "error:..." */
    external fun nativeExportTranslations(dataDir: String, target: String, outPath: String): String

    /** translated.<언어>.txt → 번역 저장소. "ok:바뀐 줄" | "error:..." */
    external fun nativeTranslateImport(dataDir: String, target: String): String

    external fun nativeTranslateClear(dataDir: String): Int

    /** 导出 `0.0001=原文`（记录过的 + 游戏包里扫描到的韩文）。"ok:条数" | "error:..." */
    external fun nativeExportNumbered(dataDir: String, gamePath: String, outPath: String): String

    /** 「重新编号」：丢掉旧编号清单重新导出。"ok:条数" | "error:..." */
    external fun nativeRenumber(dataDir: String, gamePath: String, outPath: String): String

    /** 导入带编号的译文。"ok:写入/认出" | "error:..." */
    external fun nativeSetGameProfile(text: String)

    external fun nativeImportNumbered(dataDir: String, target: String, inPath: String): String
}
