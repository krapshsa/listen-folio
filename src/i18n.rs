use crate::app_dirs;
use std::{fmt, fs, io, path::Path};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Locale {
    English,
    #[default]
    TraditionalChinese,
    SimplifiedChinese,
    Japanese,
}

impl Locale {
    pub(crate) const ALL: [Self; 4] = [
        Self::English,
        Self::TraditionalChinese,
        Self::SimplifiedChinese,
        Self::Japanese,
    ];

    pub(crate) const fn tag(self) -> &'static str {
        match self {
            Self::English => "en",
            Self::TraditionalChinese => "zh-Hant",
            Self::SimplifiedChinese => "zh-Hans",
            Self::Japanese => "ja",
        }
    }

    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::English => "English",
            Self::TraditionalChinese => "繁體中文",
            Self::SimplifiedChinese => "简体中文",
            Self::Japanese => "日本語",
        }
    }

    pub(crate) fn preferred() -> Self {
        match app_dirs::config_dir().and_then(|dir| Self::load(&dir)) {
            Ok(locale) => locale,
            Err(error) => {
                log::warn!(target: "設定", "無法讀取介面語言設定：{error}");
                Self::default()
            }
        }
    }

    pub(crate) fn save(self) -> io::Result<()> {
        self.save_to(&app_dirs::config_dir()?)
    }

    fn load(directory: &Path) -> io::Result<Self> {
        match fs::read_to_string(directory.join("locale")) {
            Ok(saved) => Ok(Self::ALL
                .into_iter()
                .find(|locale| locale.tag() == saved.trim())
                .unwrap_or_default()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error),
        }
    }

    fn save_to(self, directory: &Path) -> io::Result<()> {
        app_dirs::write_atomic(&directory.join("locale"), self.tag().as_bytes())
    }
}

macro_rules! messages {
    ($($key:ident => [$en:literal, $hant:literal, $hans:literal, $ja:literal];)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub(crate) enum Text {
            $($key,)*
        }

        impl Locale {
            pub(crate) const fn text(self, message: Text) -> &'static str {
                match (self, message) {
                    $(
                        (Self::English, Text::$key) => $en,
                        (Self::TraditionalChinese, Text::$key) => $hant,
                        (Self::SimplifiedChinese, Text::$key) => $hans,
                        (Self::Japanese, Text::$key) => $ja,
                    )*
                }
            }
        }
    };
}

messages! {
    InterfaceLanguage => ["Interface language", "介面語言", "界面语言", "表示言語"];
    InterfaceLanguageHint => ["Choose the display language for menus, labels, and messages.", "選擇選單、按鈕與提示訊息的顯示語言。", "选择菜单、按钮和提示信息的显示语言。", "メニュー、ラベル、メッセージの表示言語を選択します。"];
    LanguageSaveFailed => ["Could not save the interface language. Check that the app folder is writable and try again.", "無法儲存介面語言。請確認應用程式資料夾可寫入後再試。", "无法保存界面语言。请确认应用文件夹可写入后重试。", "表示言語を保存できませんでした。アプリのフォルダーに書き込めることを確認してから、もう一度お試しください。"];
    ClickBehavior => ["Word click behavior", "單字點擊行為", "单词点击行为", "単語クリックの動作"];
    ClickBehaviorHint => ["Choose how the radial menu appears when you click or drag a word in the transcript.", "選擇點擊或拖曳逐字稿單字時，轉盤選單的顯示方式。", "选择点击或拖动逐字稿单词时，转盘菜单的显示方式。", "文字起こしの単語をクリックまたはドラッグしたときのラジアルメニューの表示方法を選択します。"];
    RadialLabeled => ["Show icons and labels", "顯示圖示與文字", "显示图标与文字", "アイコンと文字を表示"];
    RadialLabeledHint => ["Display both icons and command names on the outer ring and center.", "在轉盤外環與中心同時顯示圖示與指令名稱。", "在转盘外环与中心同时显示图标与命令名称。", "外周と中央の両方にアイコンとコマンド名を表示します。"];
    RadialCompact => ["Icons only", "僅顯示圖示", "仅显示图标", "アイコンのみ表示"];
    RadialCompactHint => ["Use a smaller radial menu with icons only to minimize transcript overlap.", "縮小轉盤並隱藏全部指令文字，僅以圖示呈現以減少遮擋。", "缩小转盘并隐藏全部命令文字，仅以图标呈现以减少遮挡。", "コマンド名を隠してアイコンのみのコンパクトなメニューで表示します。"];
    RadialStyleSaveFailed => ["Could not save the click behavior setting. Check that the app folder is writable and try again.", "無法儲存單字點擊行為設定。請確認應用程式資料夾可寫入後再試。", "无法保存单词点击行为设置。请确认应用文件夹可写入后重试。", "単語クリックの動作設定を保存できませんでした。アプリのフォルダーに書き込めることを確認してから、もう一度お試しください。"];
    DarkTheme => ["Switch to dark mode", "切換為深色模式", "切换为深色模式", "ダークモードに切り替え"];
    LightTheme => ["Switch to light mode", "切換為淺色模式", "切换为浅色模式", "ライトモードに切り替え"];
    DiagnosticLog => ["Diagnostic log", "診斷記錄", "诊断日志", "診断ログ"];
    OpenLog => ["Open log file", "開啟記錄檔", "打开日志文件", "ログファイルを開く"];
    LogUnavailable => ["Could not create the log file.", "無法建立診斷記錄檔。", "无法创建诊断日志文件。", "診断ログファイルを作成できませんでした。"];
    Checking => ["Checking", "檢查中", "检查中", "確認中"];
    RecheckTools => ["Recheck tools", "重新檢查工具", "重新检查工具", "ツールを再確認"];
    HideVocabulary => ["Hide vocabulary cards", "隱藏單字卡", "隐藏单词卡", "単語カードを隠す"];
    ShowVocabulary => ["Show vocabulary cards", "顯示單字卡", "显示单词卡", "単語カードを表示"];
    VocabularyNeedsTranscript => ["Open a transcript to use vocabulary cards", "開啟逐字稿後即可使用單字卡", "打开逐字稿后即可使用单词卡", "文字起こしを開くと単語カードを使えます"];
    Vocabulary => ["Vocabulary cards", "單字卡", "单词卡", "単語カード"];
    VocabularyEmpty => ["Drag a word to the right in the transcript to look it up and add a card.", "在逐字稿中向右拖曳單字，即可查詢字典並新增單字卡。", "在逐字稿中向右拖动单词，即可查词并添加单词卡。", "文字起こしの単語を右にドラッグすると、辞書で検索して単語カードに追加できます。"];
    Headword => ["Headword: {}", "詞條原形：{}", "词条原形：{}", "見出し語：{}"];
    NoDefinition => ["No entry in the offline dictionary.", "離線字典中沒有這個詞。", "离线词典中没有这个词。", "オフライン辞書にこの単語はありません。"];
    DictionaryNotDownloaded => ["Offline dictionary not downloaded.", "尚未下載離線詞庫。", "尚未下载离线词库。", "オフライン辞書が未ダウンロードです。"];
    DictionaryNotInstalledHint => ["Download “{}” in Dictionary settings for offline definitions.", "尚未下載「{}」離線詞庫，前往字典設定下載即可離線查詞。", "尚未下载“{}”离线词库，前往词典设置下载即可离线查词。", "「{}」のオフライン辞書をダウンロードすると、ここで意味を表示できます。"];
    DictionaryLoading => ["Loading offline dictionary…", "正在載入離線詞庫…", "正在加载离线词库…", "オフライン辞書を読み込み中…"];
    DictionaryPreparing => ["Preparing offline dictionary…", "正在準備離線詞庫…", "正在准备离线词库…", "オフライン辞書を準備中…"];
    OpenDictionarySettings => ["Dictionary settings…", "前往字典設定…", "前往词典设置…", "辞書設定を開く…"];
    PlayAt => ["▶ Play from {}", "▶ 從 {} 播放", "▶ 从 {} 播放", "▶ {} から再生"];
    OnlineDictCambridge => ["Cambridge", "劍橋詞典", "剑桥词典", "Cambridge"];
    OnlineDictOxford => ["Oxford", "Oxford", "Oxford", "Oxford"];
    OnlineDictMerriamWebster => ["Merriam-Webster", "Merriam-Webster", "Merriam-Webster", "Merriam-Webster"];
    OnlineDictYahooTw => ["Yahoo", "Yahoo 奇摩", "Yahoo 奇摩", "Yahoo"];
    OnlineDictYoudao => ["Youdao", "有道詞典", "有道词典", "Youdao"];
    OnlineDictWeblio => ["Weblio", "Weblio", "Weblio", "Weblio"];
    OnlineDictEijiro => ["Eijiro", "英辭郎", "英辞郎", "英辞郎"];
    Dictionary => ["Dictionary", "字典", "词典", "辞書"];
    DictionaryLanguage => ["Dictionary language", "字典查詢語言", "词典查询语言", "辞書の言語"];
    DictionaryLanguageHint => ["Choose which dictionary to query first and which online dictionary links appear on vocabulary cards. Falls back to English when a word is not found.", "選擇優先查詢的字典語言與單字卡上的外部字典連結；查不到時會自動退回已下載的英英詞庫。", "选择优先查询的词典语言及单词卡上的外部词典链接；查不到时会自动回退到已下载的英英词库。", "優先して検索する辞書の言語と、単語カードに表示する外部辞書リンクを選択します。見つからない場合は英英辞書にフォールバックします。"];
    DictionaryLanguageSaveFailed => ["Could not save the dictionary language. Check that the app folder is writable and try again.", "無法儲存字典語言設定。請確認應用程式資料夾可寫入後再試。", "无法保存词典语言设置。请确认应用文件夹可写入后重试。", "辞書の言語設定を保存できませんでした。アプリのフォルダーに書き込めることを確認してから、もう一度お試しください。"];
    DictLangEnglish => ["English – English", "英英", "英英", "英英"];
    DictLangEnglishHint => ["Look up English definitions with Open English WordNet.", "使用 Open English WordNet 查詢英文釋義。", "使用 Open English WordNet 查询英文释义。", "Open English WordNet で英語の定義を検索します。"];
    DictLangTraditionalChinese => ["English – Traditional Chinese", "英漢（繁體）", "英汉（繁体）", "英中（繁体字）"];
    DictLangTraditionalChineseHint => ["Uses ECDICT converted to Traditional Chinese (Taiwan); falls back to English.", "使用 ECDICT 並即時轉為臺灣繁體用語；查不到時退回英英。", "使用 ECDICT 并实时转为台湾繁体用语；查不到时回退到英英。", "ECDICT を繁体字に変換して表示します。見つからない場合は英英にフォールバックします。"];
    DictLangSimplifiedChinese => ["English – Simplified Chinese", "英簡", "英简", "英中（簡体字）"];
    DictLangSimplifiedChineseHint => ["Uses ECDICT in Simplified Chinese; falls back to English.", "使用 ECDICT 簡體中文釋義；查不到時退回英英。", "使用 ECDICT 简体中文释义；查不到时回退到英英。", "ECDICT の簡体字定義を表示します。見つからない場合は英英にフォールバックします。"];
    DictLangJapanese => ["English – Japanese", "英和（日文）", "英日", "英和"];
    DictLangJapaneseHint => ["Uses EJDict-hand for Japanese definitions; falls back to English.", "使用 EJDict-hand 查詢日文釋義；查不到時退回英英。", "使用 EJDict-hand 查询日文释义；查不到时回退到英英。", "EJDict-hand で日本語の訳を検索します。見つからない場合は英英にフォールバックします。"];
    OfflineDictionaries => ["Offline dictionary packs", "離線詞庫", "离线词库", "オフライン辞書パック"];
    OfflineDictionariesHint => ["Downloaded directly from upstream open-source projects and stored in the app data folder.", "直接從上游開源專案下載並儲存於應用程式資料夾，不佔用安裝檔空間。", "直接从上游开源项目下载并保存在应用数据文件夹中。", "オープンソースの配布元から直接ダウンロードしてアプリのデータフォルダーに保存します。"];
    DictPackWordNet => ["English (Open English WordNet)", "英英（Open English WordNet）", "英英（Open English WordNet）", "英英（Open English WordNet）"];
    DictPackWordNetDesc => ["English definitions, irregular forms, and fallback for other languages.", "英文釋義、不規則詞形還原表，並作為其他語言查不到時的備援詞庫。", "英文释义、不规则词形还原表，并作为其他语言查不到时的回退词库。", "英語の定義と不規則変化表。他言語で見つからないときのフォールバックにも使われます。"];
    DictPackEcdict => ["English – Chinese (ECDICT)", "英漢／英簡（ECDICT）", "英汉／英简（ECDICT）", "英中（ECDICT）"];
    DictPackEcdictDesc => ["Download once to share across Traditional and Simplified Chinese.", "下載一次即可共用英漢（繁體）與英簡查詢。", "下载一次即可共用英汉（繁体）与英简查询。", "1 回のダウンロードで繁体字・簡体字の両方に対応します。"];
    DictPackEjdict => ["English – Japanese (EJDict-hand)", "英和（EJDict-hand）", "英日（EJDict-hand）", "英和（EJDict-hand）"];
    DictPackEjdictDesc => ["Public-domain English-Japanese dictionary (~47,000 entries).", "公眾領域英和詞庫（約 4.7 萬詞條）。", "公共领域英日词库（约 4.7 万词条）。", "パブリックドメインの英和辞書（約 4.7 万語）。"];
    Download => ["Download", "下載", "下载", "ダウンロード"];
    Indexing => ["Indexing", "建立索引中", "正在建立索引", "インデックス作成中"];
    DownloadItemFailed => ["Could not download {}. Check your connection or open the diagnostic log for details.", "無法下載 {}。請檢查網路連線，或開啟診斷記錄查看詳細資料。", "无法下载 {}。请检查网络连接，或打开诊断日志查看详情。", "{} をダウンロードできませんでした。ネットワーク接続を確認するか、診断ログで詳細を確認してください。"];
    DictionaryPackRemoveFailed => ["Could not remove {}. Close apps using the folder and try again.", "無法移除 {}。請確認沒有其他程式正在使用該資料夾後再試。", "无法移除 {}。请确认没有其他程序正在使用该文件夹后重试。", "{} を削除できませんでした。フォルダーを使用中のアプリを閉じてからもう一度お試しください。"];
    OpenOnYouTube => ["Open on YouTube", "在 YouTube 開啟", "在 YouTube 打开", "YouTube で開く"];
    OpenOnX => ["Open on X", "在 X 開啟", "在 X 打开", "X で開く"];
    OpenSourceUrl => ["Open source URL", "開啟來源網址", "打开来源网址", "元の URL を開く"];
    DeleteVocabularyCard => ["Delete vocabulary card", "刪除單字卡", "删除单词卡", "単語カードを削除"];
    Retry => ["Retry", "重試", "重试", "再試行"];
    VocabularyLoadFailed => ["Could not load vocabulary cards.", "無法讀取單字卡。", "无法读取单词卡。", "単語カードを読み込めませんでした。"];
    VocabularySaveFailed => ["Could not save vocabulary cards.", "無法儲存單字卡。", "无法保存单词卡。", "単語カードを保存できませんでした。"];
    VocabularyDeleteFailed => ["Could not delete the vocabulary card. Try again.", "無法刪除單字卡，請再試一次。", "无法删除单词卡，请重试。", "単語カードを削除できませんでした。もう一度お試しください。"];
    MediaTranscription => ["Media transcription", "媒體轉錄", "媒体转录", "メディアの文字起こし"];
    NewTranscript => ["New transcript", "新增逐字稿", "新建逐字稿", "文字起こしを作成"];
    StoppingTranscription => ["Stopping transcription…", "正在停止轉錄…", "正在停止转录…", "文字起こしを停止中…"];
    ResolvingVideo => ["Resolving media", "正在解析媒體資訊", "正在解析媒体信息", "メディア情報を取得中"];
    ResolvingVideoDetail => ["Fetching media formats and download URLs…", "正在讀取媒體格式與下載網址…", "正在读取媒体格式与下载地址…", "メディア形式とダウンロード URL を確認中…"];
    DownloadingAudio => ["Downloading audio", "正在下載音訊", "正在下载音频", "音声をダウンロード中"];
    DownloadingVideo => ["Downloading video", "正在下載影片", "正在下载视频", "動画をダウンロード中"];
    DownloadingVideoStream => ["Downloading video stream", "正在下載影片畫面", "正在下载视频画面", "映像ストリームをダウンロード中"];
    DownloadingAudioStream => ["Downloading audio stream", "正在下載音訊軌", "正在下载音频轨", "音声ストリームをダウンロード中"];
    ConnectingStream => ["Connecting and waiting for data…", "正在連線並等待資料…", "正在连接并等待数据…", "接続してデータを待機中…"];
    MergingVideo => ["Merging video and audio", "正在合併影片與音訊", "正在合并视频与音频", "映像と音声を結合中"];
    MergingVideoDetail => ["Combining streams with FFmpeg…", "正在使用 FFmpeg 合併影音串流…", "正在使用 FFmpeg 合并音视频流…", "FFmpeg で映像と音声を結合中…"];
    ExtractingAudio => ["Extracting audio track", "正在擷取音軌", "正在提取音轨", "音声トラックを抽出中"];
    ExtractingAudioDetail => ["Converting media to audio…", "正在轉換為音訊檔…", "正在转换为音频文件…", "メディアを音声に変換中…"];
    Transcribing => ["Transcribing", "正在產生逐字稿", "正在生成逐字稿", "文字起こし中"];
    PreparingTranscription => ["Preparing audio and model", "正在準備音訊與模型", "正在准备音频和模型", "音声とモデルを準備中"];
    LoadingModelDetail => ["Loading speech recognition model…", "正在載入語音辨識模型…", "正在加载语音识别模型…", "音声認識モデルを読み込み中…"];
    MediaFile => ["Media file", "媒體檔案", "媒体文件", "メディアファイル"];
    WebMedia => ["Web", "網路", "网络", "ウェブ"];
    StopTranscription => ["Stop transcription", "停止轉錄", "停止转录", "文字起こしを停止"];
    TranscriptionStopped => ["Transcription stopped. You can start it again.", "轉錄已停止，可以重新開始。", "转录已停止，可以重新开始。", "文字起こしを停止しました。再開できます。"];
    RetryOrChangeSource => ["Retry transcription or choose a different source.", "請重新轉錄或更換來源。", "请重新转录或更换来源。", "文字起こしを再試行するか、別の入力元を選択してください。"];
    WaitingForAcceleration => ["Transcription will start after acceleration setup finishes.", "加速設定完成後會開始轉錄。", "加速设置完成后将开始转录。", "高速化の設定が完了すると、文字起こしが始まります。"];
    WaitingForModel => ["Transcription starts automatically when the model is ready.", "模型就緒後會自動開始轉錄。", "模型准备就绪后将自动开始转录。", "モデルの準備ができると、文字起こしが自動で始まります。"];
    DropMedia => ["Drop an audio or video file here", "將音訊或影片檔案拖曳到這裡", "将音频或视频文件拖到此处", "音声または動画ファイルをここにドロップ"];
    SupportedMedia => ["Supports MP3, MP4, and M4A", "支援 MP3、MP4 和 M4A", "支持 MP3、MP4 和 M4A", "MP3、MP4、M4A に対応"];
    ChangeFile => ["Change file…", "更換檔案…", "更换文件…", "ファイルを変更…"];
    ChooseFile => ["Choose file…", "選擇檔案…", "选择文件…", "ファイルを選択…"];
    RetryTranscription => ["Retry transcription", "重新轉錄", "重新转录", "文字起こしを再試行"];
    OrUseUrl => ["Or use a URL", "或使用網址", "或使用网址", "または URL を使用"];
    ImportUrl => ["Import URL", "從網址匯入", "从网址导入", "URL から読み込む"];
    UrlPlaceholder => ["Paste a link to audio or video", "貼上音訊或影片連結", "粘贴音频或视频链接", "音声または動画のリンクを貼り付け"];
    LoadingPreview => ["Loading preview", "正在讀取媒體預覽", "正在读取媒体预览", "プレビューを読み込み中"];
    LoadingPreviewDetail => ["Fetching media details, thumbnails, and subtitles…", "正在取得媒體資訊、縮圖與字幕清單…", "正在获取媒体信息、缩略图与字幕列表…", "メディア情報・サムネイル・字幕一覧を取得中…"];
    PreviewTitleLabel => ["Title", "標題", "标题", "タイトル"];
    PreviewTitlePlaceholder => ["Enter transcript title", "輸入逐字稿標題", "输入逐字稿标题", "文字起こしのタイトルを入力"];
    PreviewDetectedLanguage => ["Original language: {}", "原語言：{}", "原语言：{}", "原語：{}"];
    PreviewSelectVideo => ["Select an item", "選擇匯入項目", "选择导入项目", "読み込む項目を選択"];
    PreviewSubtitleSection => ["Transcription source", "字幕與轉錄方式", "字幕与转录方式", "字幕と文字起こし方式"];
    PreviewUseSourceSubtitles => ["Use source subtitles with Whisper alignment", "使用來源字幕 + Whisper 對齊", "使用来源字幕 + Whisper 对齐", "元の字幕を使用＋Whisper で単語同期"];
    PreviewUseSourceSubtitlesHint => ["Keeps the original non-translated subtitle text and aligns word timestamps with Whisper", "保留非翻譯來源字幕文字，並透過 Whisper 對齊單字時間軸", "保留非翻译来源字幕文本，并通过 Whisper 对齐单词时间轴", "非翻訳の字幕テキストを保持し、Whisper で単語のタイミングを合わせます"];
    PreviewUseWhisperOnly => ["Transcribe with Whisper only", "僅使用 Whisper 辨識", "仅使用 Whisper 识别", "Whisper のみで文字起こし"];
    PreviewUseWhisperOnlyHint => ["Ignores source subtitles and transcribes directly from audio", "略過來源字幕，直接由語音辨識產生全文", "跳过来源字幕，直接由语音识别生成全文", "元の字幕を使わず、音声から直接文字起こしします"];
    PreviewNoOriginalSubtitles => ["No original-language manual subtitles were detected. Whisper will transcribe the audio.", "未偵測到原語言人工字幕，將使用 Whisper 辨識。", "未检测到原语言人工字幕，将使用 Whisper 识别。", "原語の字幕が見つかりませんでした。Whisper で文字起こしを行います。"];
    StartTranscription => ["Start transcription", "開始轉錄", "开始转录", "文字起こしを開始"];
    ChangeUrl => ["Change URL", "更換網址", "更换网址", "URL を変更"];
    CorrectionPlaceholder => ["Enter replacement text", "輸入修正後的文字", "输入更正后的文字", "修正後のテキストを入力"];
    RenamePlaceholder => ["Enter transcript name", "輸入逐字稿名稱", "输入逐字稿名称", "文字起こしの名前を入力"];
    Audio => ["Audio", "音訊", "音频", "音声"];
    Transcript => ["Transcript", "逐字稿", "逐字稿", "文字起こし"];
    Segment => ["{} segment", "{} 段", "{} 段", "{} セグメント"];
    Segments => ["{} segments", "{} 段", "{} 段", "{} セグメント"];
    SavingCorrections => ["Saving corrections…", "正在儲存修正…", "正在保存更正…", "修正内容を保存中…"];
    SavingTranscriptAndMedia => ["Saving transcript and media…", "正在儲存逐字稿與媒體…", "正在保存逐字稿和媒体…", "文字起こしとメディアを保存中…"];
    EditShortcuts => ["Enter to save · Esc or click outside to cancel", "Enter 儲存 · Esc 或點擊輸入框外取消", "Enter 保存 · Esc 或点击输入框外取消", "Enter で保存 · Esc または枠外クリックでキャンセル"];
    WordEditShortcuts => ["Enter to save · Alt+←/→ or click adjacent word to merge · Esc to cancel", "Enter 儲存 · Alt+←/→ 或點擊相鄰字合併 · Esc 取消", "Enter 保存 · Alt+←/→ 或点击相邻字合并 · Esc 取消", "Enter で保存 · Alt+←/→ または隣接する語をクリックして結合 · Esc でキャンセル"];
    IncludePreviousWord => ["Include previous word (Alt+←)", "併入前一個字（Alt+←）", "并入前一个词（Alt+←）", "前の語を結合（Alt+←）"];
    IncludeNextWord => ["Include next word (Alt+→)", "併入下一個字（Alt+→）", "并入下一个词（Alt+→）", "次の語を結合（Alt+→）"];
    WordGestures => ["Click to play from word · Drag up to copy, left to edit, right to look up, down to cancel", "點擊單字從該處播放 · 向上拖曳複製單字、向左編輯、向右查字典、向下取消", "点击单词从该处播放 · 向上拖动复制单词、向左编辑、向右查词、向下取消", "単語をクリックして再生 · 上にドラッグで単語をコピー、左で編集、右で辞書検索、下でキャンセル"];
    RetrySave => ["Retry save", "重新儲存", "重新保存", "保存を再試行"];
    NoSpeech => ["No speech was recognized. You can still play the media.", "未辨識到語音，仍可播放媒體。", "未识别到语音，仍可播放媒体。", "音声を認識できませんでした。メディアは再生できます。"];
    Saving => ["Saving…", "儲存中…", "正在保存…", "保存中…"];
    Export => ["Export ▾", "匯出 ▾", "导出 ▾", "エクスポート ▾"];
    ExportPlain => ["Export text (TXT)…", "匯出文字（TXT）…", "导出文本（TXT）…", "テキストをエクスポート（TXT）…"];
    ExportSubtitles => ["Export subtitles (SRT)…", "匯出字幕（SRT）…", "导出字幕（SRT）…", "字幕をエクスポート（SRT）…"];
    LoadingVideo => ["Loading video…", "正在載入影片…", "正在加载视频…", "動画を読み込み中…"];
    VideoSizeSmall => ["Default", "標準", "标准", "標準"];
    VideoSizeMedium => ["Theater", "劇院", "剧场", "シアター"];
    VideoSizeLarge => ["Fullscreen", "全螢幕", "全屏", "全画面"];
    VideoSizeSmallTip => ["Video above transcript (40%)", "影片佔 40% 並顯示逐字稿", "视频占 40% 并显示逐字稿", "動画を 40% 表示して文字起こしを併記"];
    VideoSizeMediumTip => ["Full-area video with subtitle overlay", "佔滿逐字稿區並於下方顯示同步字幕", "占满逐字稿区并在下方显示同步字幕", "ページいっぱいの動画と同期字幕"];
    VideoSizeLargeTip => ["Fullscreen video (Esc to exit)", "全螢幕播放（按 Esc 退出）", "全屏播放（按 Esc 退出）", "全画面表示（Esc で終了）"];
    ExitFullscreenTip => ["Exit fullscreen (Esc)", "退出全螢幕（Esc）", "退出全屏（Esc）", "全画面を終了（Esc）"];
    PlaybackSpeed => ["Playback speed", "播放速度", "播放速度", "再生速度"];
    DecreaseSpeed => ["Decrease playback speed", "降低播放速度", "降低播放速度", "再生速度を下げる"];
    IncreaseSpeed => ["Increase playback speed", "提高播放速度", "提高播放速度", "再生速度を上げる"];
    Pause => ["Pause", "暫停", "暂停", "一時停止"];
    Play => ["Play", "播放", "播放", "再生"];
    PlayFromStart => ["Play from start", "從頭播放", "从头播放", "最初から再生"];
    FollowPlayback => ["Follow playback", "跟隨播放", "跟随播放", "再生位置に追従"];
    Copy => ["Copy", "複製", "复制", "コピー"];
    Copied => ["Copied", "已複製", "已复制", "コピー済み"];
    Edit => ["Edit", "編輯", "编辑", "編集"];
    PlayHere => ["Play here", "從此播放", "从此播放", "ここから再生"];
    LookUp => ["Look up", "查字典", "查词", "辞書検索"];
    Cancel => ["Cancel", "取消", "取消", "キャンセル"];
    Delete => ["Delete", "刪除", "删除", "削除"];
    Save => ["Save", "儲存", "保存", "保存"];
    ModelMissing => ["Not downloaded", "尚未下載", "尚未下载", "未ダウンロード"];
    DownloadSelectedModel => ["Download {}", "下載 {}", "下载 {}", "{} をダウンロード"];
    Settings => ["Settings", "設定", "设置", "設定"];
    General => ["General", "一般", "常规", "一般"];
    OpenSettings => ["Open settings…", "前往設定…", "前往设置…", "設定を開く…"];
    SetupNoticeModelAndTools => ["Download a speech model and media tools to get started.", "請先下載語音辨識模型與媒體工具，即可開始轉錄。", "请先下载语音识别模型与媒体工具，即可开始转录。", "文字起こしを始めるには、音声認識モデルとメディアツールをダウンロードしてください。"];
    SetupNoticeModel => ["Download a speech model to start transcribing.", "請先下載語音辨識模型以開始轉錄。", "请先下载语音识别模型以开始转录。", "文字起こしを始めるには音声認識モデルをダウンロードしてください。"];
    SetupNoticeTools => ["Download the media tools to import media from files and URLs.", "下載媒體工具，即可從檔案和網址匯入媒體。", "下载媒体工具，即可从文件和网址导入媒体。", "ファイルや URL からメディアを読み込むには、メディアツールをダウンロードしてください。"];
    SpeechModel => ["Speech model", "語音辨識模型", "语音识别模型", "音声認識モデル"];
    ModelSetupHint => ["Required for all transcriptions", "所有轉錄都需要", "所有转录都需要", "すべての文字起こしに必要"];
    MediaTools => ["Media tools", "媒體工具", "媒体工具", "メディアツール"];
    MediaToolsHint => ["FFmpeg, yt-dlp, and QuickJS for media import", "供匯入媒體使用的 FFmpeg、yt-dlp 與 QuickJS", "用于导入媒体的 FFmpeg、yt-dlp 与 QuickJS", "メディアの読み込みに使う FFmpeg・yt-dlp・QuickJS"];
    DownloadAllTools => ["Download missing tools", "下載全部缺少的工具", "下载全部缺少的工具", "不足ツールをまとめてダウンロード"];
    Recommended => ["Recommended", "推薦", "推荐", "おすすめ"];
    Downloaded => ["Downloaded", "已下載", "已下载", "取得済み"];
    RemoveModel => ["Remove", "移除", "移除", "削除"];
    ModelSmallDesc => ["Fast and lightweight for CPU", "輕量省資源，適合一般 CPU", "轻量省资源，适合普通 CPU", "軽量・高速（CPU 向け）"];
    ModelTurboDesc => ["Balanced speed and accuracy", "速度與準度平衡", "速度与准确度平衡", "速度と精度のバランス"];
    ModelLargeDesc => ["Highest accuracy for GPU", "最高辨識準度，適合 GPU", "最高识别准确度，适合 GPU", "最高精度（GPU 向け）"];
    ModelParakeetDesc => ["Fast English engine; also powers Whisper English verification", "英文高速辨識，也可搭配 Whisper 做英文複檢", "英文高速识别，也可搭配 Whisper 做英文复检", "英語向け高速エンジン（Whisper の英語照合にも対応）"];
    DownloadModel => ["Download", "下載", "下载", "ダウンロード"];
    ModelNotDownloaded => ["Not downloaded", "未下載", "未下载", "未ダウンロード"];
    PreviewModelSection => ["Speech model", "辨識模型", "识别模型", "音声認識モデル"];
    PreviewNoReadyModel => ["No speech model is ready yet. Download a model to start transcribing.", "尚未下載任何語音辨識模型，請先下載模型再開始轉錄。", "尚未下载任何语音识别模型，请先下载模型再开始转录。", "利用可能な音声認識モデルがありません。先にモデルをダウンロードしてください。"];
    ParakeetAuditLabel => ["Verify English with Parakeet", "使用 Parakeet 英文複檢", "使用 Parakeet 英文复检", "Parakeet で英語を照合"];
    ParakeetAuditHint => ["Runs a fast second pass to recover missed words and flag disagreements", "多花數秒交叉比對，自動補回漏字並標出分歧詞", "多花数秒交叉比对，自动补回漏字并标出分歧词", "数秒の追加解析で抜けを補完し、不一致箇所を提示します"];
    ParakeetAuditEnglishOnly => ["English audio only", "僅英文適用", "仅英文适用", "英語音声のみ対応"];
    ParakeetAuditInstallHint => ["Install Parakeet to enable English verification", "安裝 Parakeet 可啟用英文複檢", "安装 Parakeet 可启用英文复检", "Parakeet をインストールすると英語照合が使えます"];
    InstallParakeet => ["Install…", "前往安裝", "前往安装", "インストールへ"];
    LocalMediaLabel => ["Local file", "本機檔案", "本地文件", "ローカルファイル"];
    AuditingWithParakeet => ["Verifying English with Parakeet", "正在以 Parakeet 複檢", "正在使用 Parakeet 复检", "Parakeet で英語を照合中"];
    AuditingWithParakeetDetail => ["Cross-checking transcript against acoustic model…", "正在交叉比對漏字與分歧詞…", "正在交叉比对漏词与分歧词…", "抜けや不一致を照合しています…"];
    AlternativeSuggestion => ["Other engine", "另一辨識", "另一识别", "別候補"];
    ModelSlowWarning => ["This model may run slowly on the detected hardware.", "此模型在目前偵測到的硬體上可能執行較慢。", "此模型在当前检测到的硬件上可能运行较慢。", "このモデルは現在のハードウェアでは動作が遅くなる可能性があります。"];
    GpuAccelerationHint => ["Detected {}. Vulkan GPU acceleration is currently unavailable.", "偵測到 {}，目前無法使用 Vulkan GPU 加速。", "检测到 {}，当前无法使用 Vulkan GPU 加速。", "{} を検出しましたが、現在 Vulkan GPU 高速化を利用できません。"];
    GpuAccelerationReadyHint => ["Using {} for Vulkan transcription acceleration.", "目前使用 {} 進行 Vulkan 轉錄加速。", "当前使用 {} 进行 Vulkan 转录加速。", "{} を使用して Vulkan 文字起こしを高速化しています。"];
    GpuAccelerationUnavailableHint => ["No Vulkan-capable GPU detected. Transcription will use the CPU.", "未偵測到支援 Vulkan 的顯示卡，將使用 CPU 進行轉錄。", "未检测到支持 Vulkan 的显卡，将使用 CPU 进行转录。", "Vulkan 対応の GPU が見つからないため、文字起こしには CPU を使用します。"];
    GpuNoticeSetupFailedTitle => ["GPU acceleration setup failed", "GPU 加速準備失敗", "GPU 加速准备失败", "GPU 高速化の準備に失敗しました"];
    GpuNoticeRunFailedTitle => ["GPU transcription failed — using CPU", "GPU 轉錄失敗，已改用 CPU", "GPU 转录失败，已改用 CPU", "GPU での文字起こしに失敗したため CPU を使用中"];
    GpuNoticeCheckingTitle => ["Checking GPU acceleration", "正在檢查 GPU 加速", "正在检查 GPU 加速", "GPU 高速化を確認中"];
    AccelerationDetails => ["Details…", "詳情…", "详情…", "詳細…"];
    AccelerationFailedBadge => ["Failed", "失敗", "失败", "失敗"];
    TranscribingWithGpu => ["Using Vulkan · {}", "使用 Vulkan 加速 · {}", "使用 Vulkan 加速 · {}", "Vulkan 高速化を使用 · {}"];
    TranscribingWithCpu => ["Using CPU", "使用 CPU 轉錄", "使用 CPU 转录", "CPU で文字起こし"];
    TranscribingWithCpuAfterFallback => ["Using CPU — GPU acceleration unavailable", "目前使用 CPU 轉錄（GPU 加速無法使用，已改用 CPU）", "当前使用 CPU 转录（GPU 加速不可用，已改用 CPU）", "CPU で文字起こし中（GPU 高速化を利用できないため切替）"];
    GraphicsCard => ["Graphics card", "顯示卡", "显卡", "グラフィックカード"];
    VideoMemory => ["Video memory (VRAM)", "顯示記憶體 (VRAM)", "显存 (VRAM)", "ビデオメモリ (VRAM)"];
    NotDetected => ["Not detected", "未偵測到", "未检测到", "未検出"];
    SystemMemory => ["System memory", "系統記憶體", "系统内存", "システムメモリ"];
    CpuThreads => ["CPU threads", "CPU 執行緒", "CPU 线程", "CPU スレッド"];
    Later => ["Later", "稍後", "稍后", "後で"];
    VerificationFailed => ["Verification failed", "驗證失敗", "验证失败", "検証に失敗"];
    DownloadAgain => ["Download again", "重新下載", "重新下载", "再ダウンロード"];
    Downloading => ["Downloading {}", "下載中 {}", "正在下载 {}", "ダウンロード中 {}"];
    Ready => ["Ready", "已就緒", "已就绪", "準備完了"];
    PreparingFailed => ["Setup failed", "準備失敗", "准备失败", "準備に失敗"];
    RetryDownload => ["Retry download", "重試下載", "重试下载", "ダウンロードを再試行"];
    Unavailable => ["Unavailable", "未提供", "不可用", "利用不可"];
    VulkanEnabled => ["Vulkan enabled", "已啟用 Vulkan", "已启用 Vulkan", "Vulkan が有効"];
    Preparing => ["Preparing", "準備中", "准备中", "準備中"];
    Installing => ["Installing", "安裝中", "正在安装", "インストール中"];
    RetryAcceleration => ["Retry acceleration", "重試加速", "重试加速", "高速化を再試行"];
    Environment => ["Setup", "環境", "环境", "環境"];
    Acceleration => ["Accel", "加速", "加速", "高速化"];
    ModelRequired => ["Missing", "待下載", "待下载", "未取得"];
    ModelDownloading => ["Fetching", "下載中", "下载中", "取得中"];
    ModelNeedsAttention => ["Issue", "需處理", "需处理", "要確認"];
    ImportLimited => ["Limited", "受限", "受限", "一部制限"];
    UpdatesAvailable => ["Updates", "可更新", "可更新", "更新あり"];
    UpdateAvailable => ["Update available", "可更新", "可更新", "更新あり"];
    FfmpegDescription => ["Audio extraction", "擷取音軌", "提取音轨", "音声トラックの抽出"];
    YtDlpDescription => ["Download media from URLs", "從網址下載媒體", "从网址下载媒体", "URL からメディアをダウンロード"];
    QuickJsDescription => ["JavaScript runtime for yt-dlp", "供 yt-dlp 解析 YouTube 頁面", "供 yt-dlp 解析 YouTube 页面", "yt-dlp の YouTube 解析用ランタイム"];
    CurrentProcessor => ["Currently using", "目前使用", "当前使用", "使用中のデバイス"];
    GpuAcceleration => ["GPU acceleration", "GPU 加速", "GPU 加速", "GPU 高速化"];
    AccelerationSetupFailed => ["Setup failed", "準備失敗", "准备失败", "設定に失敗"];
    AccelerationRunFailed => ["Transcription failed", "GPU 轉錄失敗", "GPU 转录失败", "GPU での文字起こしに失敗"];
    CpuAfterSetupFailed => ["Vulkan GPU acceleration could not be initialized. Transcription will use the CPU.", "無法初始化 Vulkan GPU 加速，轉錄將使用 CPU。", "无法初始化 Vulkan GPU 加速，转录将使用 CPU。", "Vulkan GPU 高速化を初期化できませんでした。文字起こしには CPU を使用します。"];
    CpuAfterRunFailed => ["Vulkan transcription failed. ListenFolio switched to the CPU.", "Vulkan 轉錄失敗，已切換為使用 CPU。", "Vulkan 转录失败，已切换为使用 CPU。", "Vulkan での文字起こしに失敗したため、CPU に切り替えました。"];
    ViewDiagnosticLog => ["View diagnostic log", "查看診斷記錄", "查看诊断日志", "診断ログを表示"];
    ToolMissing => ["Not found", "未找到", "未找到", "見つかりません"];
    ToolUnusable => ["Unusable", "無法使用", "无法使用", "使用不可"];
    DownloadFfmpeg => ["Download FFmpeg", "下載 FFmpeg", "下载 FFmpeg", "FFmpeg をダウンロード"];
    DownloadYtDlp => ["Download yt-dlp", "下載 yt-dlp", "下载 yt-dlp", "yt-dlp をダウンロード"];
    DownloadQuickJs => ["Download QuickJS", "下載 QuickJS", "下载 QuickJS", "QuickJS をダウンロード"];
    Update => ["Update", "更新", "更新", "更新"];
    ToolDownloadFailed => ["Download failed", "下載失敗", "下载失败", "ダウンロード失敗"];
    LoadingHistory => ["Loading transcripts…", "正在讀取歷史逐字稿…", "正在读取历史逐字稿…", "履歴を読み込み中…"];
    Opening => ["Opening…", "正在開啟…", "正在打开…", "開いています…"];
    Deleting => ["Deleting…", "正在刪除…", "正在删除…", "削除中…"];
    MoreActionsFor => ["More actions for “{}”", "「{}」的更多操作", "“{}”的更多操作", "「{}」のその他の操作"];
    Rename => ["Rename…", "重新命名…", "重命名…", "名前を変更…"];
    OpenFolder => ["Open folder", "開啟資料夾", "打开文件夹", "フォルダーを開く"];
    DeleteTranscript => ["Delete transcript…", "刪除逐字稿…", "删除逐字稿…", "文字起こしを削除…"];
    RenameTitle => ["Rename “{}”", "重新命名「{}」", "重命名“{}”", "「{}」の名前を変更"];
    DeleteTitle => ["Delete “{}”?", "要刪除「{}」嗎？", "要删除“{}”吗？", "「{}」を削除しますか？"];
    DeleteConsequences => ["The transcript folder and its media and exported files will be permanently deleted.", "逐字稿資料夾及其中的媒體與匯出檔案將永久刪除。", "逐字稿文件夹及其中的媒体和导出文件将被永久删除。", "文字起こしのフォルダーと、その中のメディアおよびエクスポート済みファイルが完全に削除されます。"];
    UnknownTime => ["Unknown time", "時間不明", "时间未知", "日時不明"];
    SavedPath => ["Saved to {}", "已儲存至 {}", "已保存到 {}", "{} に保存しました"];
    SupportedMediaFilter => ["Supported media", "支援的媒體", "支持的媒体", "対応メディア"];
    ChooseMedia => ["Choose an audio or video file", "選擇音訊或影片檔案", "选择音频或视频文件", "音声または動画ファイルを選択"];
    OneMediaFile => ["Import one media file at a time.", "請一次匯入一個媒體檔案。", "请一次导入一个媒体文件。", "メディアファイルは一度に 1 つ読み込めます。"];
    UnsupportedFile => ["Choose an MP3, MP4, or M4A file.", "請選擇 MP3、MP4 或 M4A 檔案。", "请选择 MP3、MP4 或 M4A 文件。", "MP3、MP4、M4A のいずれかのファイルを選択してください。"];
    InvalidUrl => ["Enter a complete HTTP or HTTPS URL.", "請輸入完整的 HTTP 或 HTTPS 網址。", "请输入完整的 HTTP 或 HTTPS 网址。", "HTTP または HTTPS の完全な URL を入力してください。"];
    UrlCredentials => ["Use an HTTP or HTTPS URL without sign-in credentials.", "請使用不含帳號或密碼的 HTTP 或 HTTPS 網址。", "请使用不含账号或密码的 HTTP 或 HTTPS 网址。", "ユーザー名やパスワードを含まない HTTP または HTTPS の URL を使用してください。"];
    XNoVideo => ["No downloadable video was found in this X post.", "這則 X 貼文沒有可下載的影片。", "这条 X 帖子没有可下载的视频。", "この X の投稿にはダウンロード可能な動画が見つかりませんでした。"];
    XLoginRequired => ["This X post requires sign-in or has age/access restrictions. Only public videos are supported.", "此 X 貼文需要登入或受年齡與權限限制，目前僅支援公開影片。", "此 X 帖子需要登录或受年龄与权限限制，目前仅支持公开视频。", "この X の投稿はログインまたは年齢・閲覧制限があるため読み込めません。公開動画のみ対応しています。"];
    WebNoMedia => ["No downloadable audio or video was found. Try a link to the specific item.", "找不到可下載的音訊或影片。請試貼單一項目的連結。", "找不到可下载的音频或视频。请尝试粘贴单个项目的链接。", "ダウンロードできる音声や動画が見つかりませんでした。個別の項目へのリンクをお試しください。"];
    WebPreviewFailed => ["Could not read this link. Try again or check the diagnostic log.", "無法讀取此連結。請重試，或查看診斷記錄。", "无法读取此链接。请重试，或查看诊断日志。", "このリンクを読み込めませんでした。再試行するか、診断ログを確認してください。"];
    WebLoginRequired => ["This link requires sign-in or has access restrictions. Try a public link.", "此連結需要登入或有存取限制。請改用公開連結。", "此链接需要登录或有访问限制。请改用公开链接。", "このリンクにはログインが必要か、アクセスが制限されています。公開リンクをお試しください。"];
    WebRateLimited => ["The site is limiting requests. Try again later.", "網站暫時限制了請求次數。請稍後再試。", "网站暂时限制了请求次数。请稍后重试。", "サイトがリクエストを制限しています。しばらくしてから再試行してください。"];
    WebLiveUnavailable => ["Use a recording link to import a live event.", "請使用直播存檔的連結匯入。", "请使用直播回放的链接导入。", "ライブ配信を読み込むには、アーカイブのリンクを使ってください。"];
    WebSelectionChanged => ["The selected item has changed. Open the link again to refresh the preview.", "所選項目已變更。請重新開啟連結以更新預覽。", "所选项目已更改。请重新打开链接以更新预览。", "選択した項目が変更されました。リンクを開き直してプレビューを更新してください。"];
    PickerFailed => ["Could not open the file picker.", "無法開啟檔案選擇視窗。", "无法打开文件选择窗口。", "ファイル選択画面を開けませんでした。"];
    ModelFailed => ["Could not prepare the Whisper model. Retry the download.", "無法準備 Whisper 模型，請重試下載。", "无法准备 Whisper 模型，请重试下载。", "Whisper モデルを準備できませんでした。ダウンロードを再試行してください。"];
    MediaPreparationFailed => ["Could not prepare the media. Check the source or open the diagnostic log for details.", "無法準備媒體。請檢查來源，或開啟診斷記錄查看詳細資料。", "无法准备媒体。请检查来源，或打开诊断日志查看详情。", "メディアを準備できませんでした。入力元を確認するか、診断ログで詳細を確認してください。"];
    FfmpegMissing => ["FFmpeg is not installed yet. Download it to extract audio and play video.", "尚未安裝 FFmpeg，請下載以擷取音軌與播放影片。", "尚未安装 FFmpeg，请下载以提取音轨与播放视频。", "FFmpeg が未インストールです。音声抽出と動画再生のためにダウンロードしてください。"];
    YtDlpMissing => ["Download yt-dlp to import media from URLs.", "請下載 yt-dlp 以從網址匯入媒體。", "请下载 yt-dlp 以从网址导入媒体。", "URL からメディアを読み込むには、yt-dlp をダウンロードしてください。"];
    QuickJsMissing => ["QuickJS is not installed yet. Download it for yt-dlp to parse YouTube pages.", "尚未安裝 QuickJS，請下載以供 yt-dlp 解析 YouTube 頁面。", "尚未安装 QuickJS，请下载以供 yt-dlp 解析 YouTube 页面。", "QuickJS が未インストールです。yt-dlp で YouTube を解析するためにダウンロードしてください。"];
    HistoryLoadFailed => ["Could not load transcript history.", "無法讀取歷史逐字稿。", "无法读取历史逐字稿。", "文字起こしの履歴を読み込めませんでした。"];
    HistoryOpenFailed => ["Could not open this transcript.", "無法開啟這份逐字稿。", "无法打开这份逐字稿。", "この文字起こしを開けませんでした。"];
    HistorySaveFailed => ["Could not save the transcript to history.", "無法將逐字稿儲存至歷史記錄。", "无法将逐字稿保存到历史记录。", "文字起こしを履歴に保存できませんでした。"];
    HistoryDeleteFailed => ["Could not delete the transcript. Close apps using its folder and try again.", "無法刪除逐字稿。請關閉正在使用該資料夾的程式，再試一次。", "无法删除逐字稿。请关闭正在使用该文件夹的程序，然后重试。", "文字起こしを削除できませんでした。フォルダーを使用中のアプリを閉じてから、もう一度お試しください。"];
    HistoryCleanupFailed => ["The transcript was deleted, but some files could not be removed. See the diagnostic log for details.", "已刪除逐字稿，但部分檔案無法移除。詳細資料請見診斷記錄。", "已删除逐字稿，但部分文件无法移除。详情请查看诊断日志。", "文字起こしは削除されましたが、一部のファイルを削除できませんでした。詳細は診断ログを確認してください。"];
    HistoryRenameFailed => ["Could not rename the transcript. Check folder permissions and close apps using it.", "無法重新命名逐字稿。請檢查資料夾權限，並關閉正在使用該資料夾的程式。", "无法重命名逐字稿。请检查文件夹权限，并关闭正在使用该文件夹的程序。", "文字起こしの名前を変更できませんでした。フォルダーの権限を確認し、使用中のアプリを閉じてください。"];
    DuplicateName => ["A folder with that name already exists. Choose a different name.", "已有同名資料夾，請使用其他名稱。", "已有同名文件夹，请使用其他名称。", "同じ名前のフォルダーがあります。別の名前を入力してください。"];
    InvalidName => ["Enter a valid transcript name.", "請輸入有效的逐字稿名稱。", "请输入有效的逐字稿名称。", "文字起こしの有効な名前を入力してください。"];
    NameTooLong => ["The name is too long. Enter a shorter name.", "名稱太長，請縮短後再試。", "名称过长，请缩短后重试。", "名前が長すぎます。短い名前を入力してください。"];
    EditSaveFailed => ["Could not save the correction. Press Enter to retry.", "無法儲存修正。請按 Enter 重試。", "无法保存更正。请按 Enter 重试。", "修正内容を保存できませんでした。Enter キーで再試行できます。"];
    ExportFailed => ["Could not save the export. Check that the destination is writable.", "無法儲存匯出檔案。請確認目的地可寫入。", "无法保存导出文件。请确认目标位置可写入。", "エクスポートしたファイルを保存できませんでした。保存先に書き込めることを確認してください。"];
    ExportExtension => ["Use the .txt or .srt file extension.", "請使用 .txt 或 .srt 副檔名。", "请使用 .txt 或 .srt 文件扩展名。", "拡張子には .txt または .srt を使用してください。"];
    SubtitleChanged => ["The subtitle file changed outside ListenFolio. Your edits are in the transcript. Export the subtitles again.", "字幕檔已在 ListenFolio 外修改。修正已儲存在逐字稿中，請重新匯出字幕。", "字幕文件已在 ListenFolio 外修改。更正已保存在逐字稿中，请重新导出字幕。", "字幕ファイルが ListenFolio の外部で変更されました。修正内容は文字起こしに保存されています。字幕を再エクスポートしてください。"];
    SubtitleReadFailed => ["Could not read the original subtitle file. Export the subtitles again.", "無法讀取原始字幕檔，請重新匯出字幕。", "无法读取原始字幕文件，请重新导出字幕。", "元の字幕ファイルを読み込めませんでした。字幕を再エクスポートしてください。"];
    TranscriptionFailed => ["Transcription failed. Retry or open the diagnostic log for details.", "轉錄失敗。請重試，或開啟診斷記錄查看詳細資料。", "转录失败。请重试，或打开诊断日志查看详情。", "文字起こしに失敗しました。再試行するか、診断ログで詳細を確認してください。"];
    PlaybackFailed => ["Could not play the media. See the diagnostic log for details.", "無法播放媒體。詳細資料請見診斷記錄。", "无法播放媒体。详情请查看诊断日志。", "メディアを再生できませんでした。詳細は診断ログを確認してください。"];
    VideoFailed => ["Could not load video. See the diagnostic log for details.", "無法載入影片。詳細資料請見診斷記錄。", "无法加载视频。详情请查看诊断日志。", "動画を読み込めませんでした。詳細は診断ログを確認してください。"];
    EmptyCorrection => ["Enter the corrected text.", "請輸入修正後的文字。", "请输入更正后的文字。", "修正後のテキストを入力してください。"];
    AnkiTab => ["Anki", "Anki", "Anki", "Anki"];
    ExportAnki => ["Export Anki…", "匯出 Anki…", "导出 Anki…", "Anki に書き出し…"];
    ExportAnkiMenu => ["Anki deck (.apkg)…", "Anki 單字卡 (.apkg)…", "Anki 单词卡 (.apkg)…", "Anki デッキ (.apkg)…"];
    AnkiCardStyle => ["Anki flashcard style", "Anki 單字卡樣式", "Anki 单词卡样式", "Anki 単語カードのスタイル"];
    AnkiCardStyleHint => ["Choose the card layout, fields, and deck structure used when exporting .apkg files.", "設定匯出 .apkg 時使用的卡片版型、欄位與牌組結構。", "设置导出 .apkg 时使用的卡片版型、字段和牌组结构。", ".apkg 書き出し時のカード構成・表示項目・デッキ構造を設定します。"];
    AnkiResetDefaults => ["Reset defaults", "重設預設值", "恢复默认", "初期値に戻す"];
    AnkiSettingsSaveFailed => ["Could not save the Anki style settings. Check that the app folder is writable and try again.", "無法儲存 Anki 樣式設定。請確認應用程式資料夾可寫入後再試。", "无法保存 Anki 样式设置。请确认应用文件夹可写入后重试。", "Anki スタイル設定を保存できませんでした。アプリのフォルダーに書き込めることを確認してから再試行してください。"];
    AnkiCardPreset => ["Card mode", "卡片模式", "卡片模式", "カード形式"];
    AnkiPresetWordFirst => ["Word card", "單字卡", "单词卡", "単語カード"];
    AnkiPresetWordFirstHint => ["Front shows the word; back reveals definitions and context.", "正面顯示單字，背面顯示釋義與例句。", "正面显示单词，背面显示释义和例句。", "表面に単語、裏面に意味と例文を表示します。"];
    AnkiPresetSentenceFirst => ["Context sentence", "語境例句卡", "语境例句卡", "文脈例文カード"];
    AnkiPresetSentenceFirstHint => ["Front shows the full sentence; back reveals the word and definitions.", "正面顯示完整例句，背面顯示單字與釋義。", "正面显示完整例句，背面显示单词和释义。", "表面に例文全体、裏面に単語と意味を表示します。"];
    AnkiPresetCloze => ["Fill-in-the-blank", "例句填空卡", "例句填空卡", "穴埋めカード"];
    AnkiPresetClozeHint => ["Front hides the target word in the sentence; back restores it with definitions.", "正面隱藏例句中的目標單字，背面還原單字與釋義。", "正面隐藏例句中的目标单词，背面还原单词和释义。", "表面で例文中の単語を隠し、裏面で単語と意味を表示します。"];
    AnkiCardFields => ["Card content", "卡片內容", "卡片内容", "表示項目"];
    AnkiShowSentence => ["Include context sentence", "附帶例句", "附带例句", "例文を含める"];
    AnkiHighlightWord => ["Highlight target word in sentence", "在例句中高亮目標單字", "在例句中高亮目标单词", "例文内の対象単語を強調表示"];
    AnkiShowHeadword => ["Show dictionary headword", "顯示詞典原形", "显示词典原形", "辞書の原形（見出し語）を表示"];
    AnkiShowSource => ["Show transcript title and timestamp", "顯示逐字稿來源與時間點", "显示逐字稿来源和时间点", "文字起こしのタイトルと時刻を表示"];
    AnkiAppearance => ["Appearance", "外觀樣式", "外观样式", "外観"];
    AnkiLayoutTheme => ["Style", "版面風格", "版面风格", "レイアウト"];
    AnkiThemeClean => ["Clean", "簡潔", "简洁", "シンプル"];
    AnkiThemeClassic => ["Classic", "經典置中", "经典居中", "クラシック"];
    AnkiThemeCompact => ["Compact", "緊湊", "紧凑", "コンパクト"];
    AnkiFontSize => ["Font size", "字體大小", "字体大小", "文字サイズ"];
    AnkiFontSmall => ["Small", "小", "小", "小"];
    AnkiFontMedium => ["Medium", "中", "中", "中"];
    AnkiFontLarge => ["Large", "大", "大", "大"];
    AnkiAccentColor => ["Accent color", "強調色", "强调色", "アクセント色"];
    AnkiAccentBlue => ["Blue", "藍", "蓝", "ブルー"];
    AnkiAccentAmber => ["Amber", "琥珀", "琥珀", "アンバー"];
    AnkiAccentGreen => ["Green", "綠", "绿", "グリーン"];
    AnkiAccentNeutral => ["Neutral", "中性", "中性", "ニュートラル"];
    AnkiDeckSection => ["Default deck", "預設牌組", "默认牌组", "既定のデッキ"];
    AnkiDeckPlaceholder => ["ListenFolio", "ListenFolio", "ListenFolio", "ListenFolio"];
    AnkiSubdeckPerTranscript => ["Create a subdeck per transcript", "依逐字稿建立子牌組", "按逐字稿创建子牌组", "文字起こしごとにサブデッキを作成"];
    AnkiDeckPreview => ["Deck: {}", "牌組：{}", "牌组：{}", "デッキ：{}"];
    AnkiPreview => ["Preview", "即時預覽", "实时预览", "プレビュー"];
    AnkiFront => ["Front", "正面", "正面", "表面"];
    AnkiBack => ["Back", "背面", "背面", "裏面"];
    AnkiLight => ["Light", "淺色", "浅色", "ライト"];
    AnkiDark => ["Dark", "深色", "深色", "ダーク"];
    AnkiExportTitle => ["Export Anki flashcards", "匯出 Anki 單字卡", "导出 Anki 单词卡", "Anki 単語カードを書き出し"];
    AnkiScopeCurrent => ["Current transcript", "目前逐字稿", "当前逐字稿", "現在の文字起こし"];
    AnkiScopeBatch => ["Multiple transcripts", "跨多份批量匯出", "跨多份批量导出", "複数まとめて書き出し"];
    AnkiNoCardsCurrent => ["No vocabulary cards in this transcript yet.", "這份逐字稿目前沒有單字卡。", "这份逐字稿目前没有单词卡。", "この文字起こしには単語カードがありません。"];
    AnkiNoCardsAnywhere => ["No saved vocabulary cards found in any transcript yet.", "目前所有逐字稿中都沒有可匯出的單字卡。", "目前所有逐字稿中都没有可导出的单词卡。", "書き出せる単語カードがまだありません。"];
    AnkiNoCardsSelected => ["Select at least one transcript with vocabulary cards.", "請至少選擇一份包含單字卡的逐字稿。", "请至少选择一份包含单词卡的逐字稿。", "単語カードがある文字起こしを1つ以上選択してください。"];
    AnkiCardCount => ["{} cards", "{} 張單字卡", "{} 张单词卡", "{} 枚のカード"];
    AnkiTranscriptCount => ["{} transcripts", "{} 份逐字稿", "{} 份逐字稿", "{} 件の文字起こし"];
    AnkiBatchHint => ["Choose transcripts to bundle into one .apkg deck:", "選擇要打包成同一份 .apkg 的逐字稿：", "选择要打包为同一份 .apkg 的逐字稿：", "1つの .apkg にまとめる文字起こしを選択："];
    AnkiSelectAll => ["Select all", "全選", "全选", "すべて選択"];
    AnkiDeselectAll => ["Clear all", "取消全選", "取消全选", "選択解除"];
    AnkiScanningTranscripts => ["Scanning vocabulary cards…", "正在掃描各份逐字稿的單字卡…", "正在扫描各份逐字稿的单词卡…", "単語カードをスキャン中…"];
    AnkiStyleSummary => ["Style: {}", "樣式：{}", "样式：{}", "スタイル：{}"];
    AnkiCustomizeStyle => ["Customize style…", "自訂樣式…", "自定义样式…", "スタイル設定…"];
    AnkiExporting => ["Exporting .apkg…", "正在匯出 .apkg…", "正在导出 .apkg…", ".apkg を書き出し中…"];
    AnkiExportAction => ["Export .apkg", "匯出 .apkg", "导出 .apkg", ".apkg を書き出し"];
    AnkiExportedCount => ["Exported {} cards", "已匯出 {} 張單字卡", "已导出 {} 张单词卡", "{} 枚のカードを書き出しました"];
    AnkiExportFailed => ["Could not export the Anki package. Check that the destination is writable.", "無法匯出 Anki 檔案，請確認目的地可寫入。", "无法导出 Anki 文件，请确认目标位置可写入。", "Anki パッケージを書き出せませんでした。保存先に書き込めることを確認してください。"];
    AnkiExportExtension => ["Use the .apkg file extension.", "請使用 .apkg 副檔名。", "请使用 .apkg 文件扩展名。", "拡張子には .apkg を使用してください。"];
    AnkiDone => ["Done", "完成", "完成", "完了"];
    AppUpdates => ["Application updates", "應用程式更新", "应用更新", "アプリのアップデート"];
    AppUpdatesHint => ["Check and install updates from GitHub Releases while keeping all local data.", "透過 GitHub Releases 檢查並安裝更新，所有本機資料都會保留。", "通过 GitHub Releases 检查并安装更新，所有本地数据都会保留。", "GitHub Releases から更新を確認・インストールします。ローカルデータはすべて保持されます。"];
    CurrentVersion => ["Current version v{}", "目前版本 v{}", "当前版本 v{}", "現在のバージョン v{}"];
    CheckForUpdates => ["Check for updates", "檢查更新", "检查更新", "更新を確認"];
    CheckingForUpdates => ["Checking GitHub Releases…", "正在檢查 GitHub Releases…", "正在检查 GitHub Releases…", "GitHub Releases を確認中…"];
    UpToDate => ["Up to date", "已是最新版本", "已是最新版本", "最新バージョンです"];
    NewVersionAvailable => ["Version v{} is available", "發現新版本 v{}", "发现新版本 v{}", "新しいバージョン v{} が利用可能です"];
    DownloadUpdate => ["Download update", "下載更新", "下载更新", "アップデートをダウンロード"];
    DownloadingUpdate => ["Downloading v{}", "正在下載 v{}", "正在下载 v{}", "v{} をダウンロード中"];
    ExtractingUpdate => ["Verifying and extracting update…", "正在驗證並解壓更新檔…", "正在校验并解压更新文件…", "アップデートを検証して展開中…"];
    UpdateReadyToRestart => ["Version v{} is ready to install", "新版本 v{} 已準備就緒", "新版本 v{} 已准备就绪", "バージョン v{} のインストール準備が完了しました"];
    UpdateReadyHint => ["Restart ListenFolio to apply the update. Your transcripts, models, dictionaries, and settings will be preserved.", "重新啟動 ListenFolio 即可套用更新，所有逐字稿、模型、詞庫與設定都會保留。", "重新启动 ListenFolio 即可应用更新，所有逐字稿、模型、词库和设置都会保留。", "ListenFolio を再起動して更新を適用します。文字起こし、モデル、辞書、設定はすべて保持されます。"];
    RestartAndUpdate => ["Restart and update", "立即重啟並更新", "立即重启并更新", "再起動して更新"];
    UpdateBusyHint => ["Finish active transcription, downloads, or exports before restarting.", "請先等待目前的轉錄、下載或匯出作業完成後再重啟。", "请先等待当前的转录、下载或导出任务完成后再重启。", "進行中の文字起こし、ダウンロード、または書き出しが完了してから再起動してください。"];
    ViewReleaseNotes => ["View release notes on GitHub", "在 GitHub 查看更新內容", "在 GitHub 查看更新内容", "GitHub でリリースノートを見る"];
    OpenGitHubReleases => ["Open GitHub Releases", "前往 GitHub Releases", "前往 GitHub Releases", "GitHub Releases を開く"];
    AutoCheckUpdates => ["Automatically check for updates on startup", "啟動時自動檢查更新", "启动时自动检查更新", "起動時に自動で更新を確認する"];
    AutoCheckUpdatesSaveFailed => ["Could not save the update preference. Check that the app folder is writable and try again.", "無法儲存自動檢查更新設定。請確認應用程式資料夾可寫入後再試。", "无法保存自动检查更新设置。请确认应用文件夹可写入后重试。", "自動更新確認の設定を保存できませんでした。アプリのフォルダーに書き込めることを確認してから、もう一度お試しください。"];
    UpdateCheckFailedNetwork => ["Could not reach GitHub. Check your internet connection and try again.", "無法連線至 GitHub，請確認網路連線後再試。", "无法连接到 GitHub，请确认网络连接后重试。", "GitHub に接続できませんでした。インターネット接続を確認して再試行してください。"];
    UpdateCheckFailedRateLimited => ["GitHub API rate limit reached. Try again later or open GitHub Releases directly.", "GitHub API 請求次數已達上限，請稍後再試或直接前往 GitHub Releases 查看。", "GitHub API 请求次数已达上限，请稍后再试或直接前往 GitHub Releases 查看。", "GitHub API のレート制限に達しました。しばらくしてから再試行するか、GitHub Releases を直接開いてください。"];
    UpdateFailedNotWritable => ["The application folder is not writable. Move ListenFolio to a writable folder or download the release manually from GitHub.", "應用程式資料夾無法寫入。請將 ListenFolio 移至可寫入的資料夾，或直接從 GitHub 手動下載覆蓋。", "应用文件夹无法写入。请将 ListenFolio 移动到可写入的文件夹，或直接从 GitHub 手动下载覆盖。", "アプリのフォルダーに書き込めません。書き込み可能なフォルダーに移動するか、GitHub から手動でダウンロードしてください。"];
    UpdateFailedIntegrity => ["The update package failed verification and was not installed. Try again or download it from GitHub Releases.", "更新檔驗證失敗，已中止安裝。請重試或前往 GitHub Releases 手動下載。", "更新包校验失败，已中止安装。请重试或前往 GitHub Releases 手动下载。", "アップデートパッケージの検証に失敗したためインストールを中止しました。再試行するか、GitHub Releases から手動でダウンロードしてください。"];
    UpdateFailedApply => ["Could not launch the updater. Check folder permissions and try again, or update manually from GitHub Releases.", "無法啟動更新程序。請確認資料夾權限後再試，或前往 GitHub Releases 手動更新。", "无法启动更新程序。请确认文件夹权限后重试，或前往 GitHub Releases 手动更新。", "アップデーターを起動できませんでした。フォルダーの権限を確認して再試行するか、GitHub Releases から手動で更新してください。"];
    UpdateFailedGeneric => ["Could not complete the update. Open the diagnostic log for details and try again.", "更新過程發生錯誤，請開啟診斷記錄查看詳細資訊後重試。", "更新过程发生错误，请打开诊断日志查看详细信息后重试。", "アップデートを完了できませんでした。診断ログで詳細を確認してから再試行してください。"];
    RetryUpdate => ["Retry", "重試", "重试", "再試行"];
    SettingsUpdateAvailableTip => ["Settings · Update v{} available", "設定 · 發現新版本 v{}", "设置 · 发现新版本 v{}", "設定 · 新バージョン v{} あり"];
    SettingsUpdateReadyTip => ["Settings · Update v{} ready to install", "設定 · 新版本 v{} 已就緒", "设置 · 新版本 v{} 已就绪", "設定 · バージョン v{} の準備完了"];
}

impl fmt::Display for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(Locale::default().text(*self))
    }
}

impl Locale {
    pub(crate) fn with_value(self, message: Text, argument: impl fmt::Display) -> String {
        let template = self.text(message);
        match template.split_once("{}") {
            Some((before, after)) => format!("{before}{argument}{after}"),
            None => template.to_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locale_preference_round_trips_all_languages() -> io::Result<()> {
        let sandbox = tempfile::tempdir()?;
        let config = sandbox.path().join("config");
        for locale in Locale::ALL {
            locale.save_to(&config)?;
            assert_eq!(Locale::load(&config)?, locale);
        }
        Ok(())
    }

    #[test]
    fn missing_or_unknown_preference_defaults_to_traditional_chinese() -> io::Result<()> {
        let config = tempfile::tempdir()?;
        assert_eq!(Locale::load(config.path())?, Locale::TraditionalChinese);
        fs::write(config.path().join("locale"), "unknown")?;
        assert_eq!(Locale::load(config.path())?, Locale::TraditionalChinese);
        Ok(())
    }
}
