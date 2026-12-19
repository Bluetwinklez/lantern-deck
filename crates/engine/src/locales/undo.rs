// Canonical labels for undoable commands and their available translations.

use super::Language;

macro_rules! labels {
    ($($key:ident => $english:literal $(, $ukrainian:literal)?;)*) => {
        pub(crate) enum Label { $($key,)* }

        impl Label {
            pub(crate) const fn english(self) -> &'static str {
                match self { $(Self::$key => $english,)* }
            }
        }

        pub(super) fn localized(label: &str, language: Language) -> &str {
            if matches!(language, Language::English) {
                return label;
            }
            match label {
                $($english => catalog!(@uk $english $(, $ukrainian)?),)*
                _ => label,
            }
        }
    };
}

labels! {
    AnimationSet => "Animation Styles";
    AnimationAdd => "Add Animation";
    AnimationRemove => "Remove Animation";
    AnimationMove => "Reorder Animation";
    AnimationTiming => "Timing";
    AnimationOptions => "Effect Options";
    AnimationClear => "Remove All Animations";
    AnimationPainterApply => "Apply Animation";
    GuideAdd => "Add Guide";
    GuideMove => "Move Guide";
    GuideDelete => "Delete Guide";
    ArrangeBringToFront => "Bring to Front", "На передній план";
    ArrangeBringForward => "Bring Forward", "Перемістити вперед";
    ArrangeSendBackward => "Send Backward", "Перемістити назад";
    ArrangeSendToBack => "Send to Back", "На задній план";
    ArrangeReorder => "Reorder Objects";
    ArrangeGroup => "Group", "Групувати";
    ArrangeUngroup => "Ungroup", "Розгрупувати";
    ArrangeRegroup => "Regroup", "Перегрупувати";
    ArrangeAlign => "Align", "Вирівняти";
    ArrangeDistribute => "Distribute";
    ArrangeRotateLeft => "Rotate Left 90°", "Повернути ліворуч на 90°";
    ArrangeRotateRight => "Rotate Right 90°", "Повернути праворуч на 90°";
    ArrangeFlipHorizontal => "Flip Horizontal", "Віддзеркалити горизонтально";
    ArrangeFlipVertical => "Flip Vertical", "Віддзеркалити вертикально";
    ArrangeNudge => "Nudge";
    PictureArtisticEffect => "Artistic Effects";
    PictureRemoveBackground => "Remove Background", "Видалити тло";
    PictureCompress => "Compress Pictures", "Стиснути зображення";
    DesignTheme => "Themes", "Теми";
    DesignBrowseTheme => "Browse for Themes…", "Огляд тем…";
    DesignColors => "Colors", "Кольори";
    DesignVariant => "Variants";
    DesignFonts => "Fonts", "Шрифти";
    DesignEffects => "Effects", "Ефекти";
    DesignBackground => "Format Background", "Формат тла";
    DesignHideBackgroundGraphics => "Hide Background Graphics";
    DesignSlideSize => "Slide Size", "Розмір слайда";
    DesignHeaderFooter => "Header and Footer…";
    ViewHandoutMaster => "Handout Master", "Зразок видач";
    HandoutPlaceholders => "Handout Placeholders";
    ViewNotesMaster => "Notes Master", "Зразок нотаток";
    NotesPlaceholders => "Notes Placeholders";
    MasterInsertLayout => "Insert Layout";
    MasterRenameLayout => "Rename Layout", "Перейменувати макет";
    MasterDeleteLayout => "Delete Layout";
    MasterInsertPlaceholder => "Insert Placeholder";
    MasterPreserve => "Preserve", "Зберегти зразок";
    MasterPlaceholders => "Layout Placeholders";
    EditCut => "Cut", "Вирізати";
    EditPaste => "Paste", "Вставити";
    EditPasteSpecial => "Paste Special", "Спеціальне вставлення";
    EditPasteText => "Paste and Match Formatting", "Вставити з форматуванням місця призначення";
    EditDelete => "Delete", "Видалити";
    FileProperties => "Properties", "Властивості";
    TextReplace => "Replace", "Замінити";
    FormatBold => "Bold", "Напівжирний";
    FormatItalic => "Italic", "Курсив";
    FormatUnderline => "Underline", "Підкреслення";
    FormatStrikethrough => "Strikethrough", "Закреслення";
    FormatSuperscript => "Superscript", "Верхній індекс";
    FormatSubscript => "Subscript", "Нижній індекс";
    FormatFont => "Font", "Шрифт";
    FormatSize => "Font Size";
    FormatGrow => "Increase Font Size", "Збільшити розмір шрифту";
    FormatShrink => "Decrease Font Size", "Зменшити розмір шрифту";
    FormatColor => "Font Color", "Колір шрифту";
    FormatTextTransparency => "Text Transparency";
    FormatLanguage => "Language", "Мова";
    FormatLanguageAll => "Language for All Text";
    FormatHighlight => "Text Highlight Color", "Колір виділення тексту";
    FormatCase => "Change Case", "Змінити регістр";
    FormatCaps => "Caps", "Великі літери";
    FormatSpacing => "Character Spacing", "Інтервал між символами";
    FormatClear => "Clear All Formatting", "Очистити все форматування";
    FormatFontDialog => "Font…", "Шрифт…";
    FormatTextShadow => "Text Shadow";
    FormatTextOutline => "Text Outline", "Контур тексту";
    FormatTextWarp => "Text Transform";
    FormatRtl => "Right-to-Left Text Direction";
    FormatAlignLeft => "Align Left", "Вирівняти за лівим краєм";
    FormatAlignCenter => "Center", "По центру";
    FormatAlignRight => "Align Right", "Вирівняти за правим краєм";
    FormatJustify => "Justify", "За шириною";
    FormatBullets => "Bullets", "Маркери";
    FormatNumbering => "Numbering", "Нумерація";
    FormatIndent => "Increase List Level", "Знизити рівень елемента списку";
    FormatOutdent => "Decrease List Level", "Підвищити рівень елемента списку";
    FormatLineSpacing => "Line Spacing", "Міжрядковий інтервал";
    FormatParagraph => "Paragraph…", "Абзац…";
    FormatTabs => "Tabs…", "Табуляція…";
    FormatAnchor => "Align Text", "Вирівнювання тексту";
    FormatDirection => "Text Direction", "Напрямок тексту";
    FormatColumns => "Columns", "Стовпці";
    FormatAutofit => "Autofit";
    FormatWrap => "Wrap Text in Shape";
    FormatMargins => "Text Box Margins";
    FormatPainterApply => "Paste Formatting", "Вставити форматування";
    DesignApplyIdea => "Apply Design Idea";
    ShapeInsert => "Shapes", "Фігури";
    InsertIcon => "Icons", "Піктограми";
    InsertTextBox => "Text Box", "Текстове поле";
    InsertPicture => "Picture from File…";
    InsertPhotoAlbum => "Photo Album…", "Фотоальбом…";
    InsertPhotoAlbumEdit => "Edit Photo Album…", "Редагувати фотоальбом…";
    InsertTable => "Table…";
    InsertChart => "Chart…";
    InsertAudio => "Audio from File…";
    InsertVideo => "Video from File…";
    InsertWordArt => "Decorative Text", "Декоративний текст";
    InsertSlideNumber => "Slide Number";
    InsertDateTime => "Date & Time";
    InsertEquation => "Equation", "Формула";
    InsertSymbol => "Symbol", "Символ";
    ShapeAction => "Action Settings", "Параметри дії";
    InsertHyperlink => "Link", "Посилання";
    ChartType => "Change Chart Type";
    ChartData => "Edit Data";
    ChartOptions => "Chart Elements";
    InsertSmartArt => "Diagram", "Схема";
    InsertActionButton => "Action Buttons";
    MediaPosterFrame => "Poster Frame";
    ShapeMerge => "Merge Shapes", "Об’єднати фігури";
    PictureStyle => "Picture Styles";
    ShapeMovePoint => "Move Point";
    ShapeAddPoint => "Add Point", "Додати точку";
    ShapePointType => "Point Type";
    ShapeMoveHandle => "Move Handle";
    ShapeDeletePoint => "Delete Point", "Видалити точку";
    ShapeDeleteSegment => "Delete Segment", "Видалити сегмент";
    ShapeSegmentType => "Segment Type";
    ShapeOpenPath => "Open Path", "Розімкнути контур";
    ShapeClosePath => "Close Path", "Замкнути контур";
    PictureRecolor => "Recolor", "Перефарбувати";
    PictureTransparentColor => "Set Transparent Color", "Установити прозорий колір";
    SlideReuse => "Reuse Slides…", "Повторно використати слайди…";
    CommentAdd => "New Comment", "Новий коментар";
    CommentReply => "Reply";
    CommentDelete => "Delete Comment";
    CommentResolve => "Resolve Thread";
    ReviewSpellingChange => "Change Spelling";
    ReviewReplaceWord => "Insert Synonym";
    ReviewAccept => "Accept Revision";
    ShowSetup => "Set Up Slide Show…";
    ShowCustomShow => "Custom Slide Show";
    SelectionSelect => "Select", "Вибрати";
    SelectionShowAll => "Show All", "Показати все";
    SelectionHideAll => "Hide All", "Приховати все";
    ShapeConnect => "Connect Shapes";
    ShapeFreeform => "Freeform";
    DrawInkToShape => "Ink to Shape";
    ShapeSetBounds => "Position and Size";
    ShapeSizePosition => "Size and Position…", "Розмір і розташування…";
    ShapeFlip => "Flip";
    ShapeChange => "Change Shape", "Змінити фігуру";
    ShapeSmoothCorners => "Smooth Corners", "Згладити кути";
    ShapeFill => "Shape Fill", "Заливка фігури";
    ShapeLine => "Shape Outline", "Контур фігури";
    ShapeEffects => "Shape Effects", "Ефекти фігури";
    ShapeQuickStyle => "Quick Styles";
    ShapeRename => "Rename", "Перейменувати";
    ShapeAltText => "Alt Text", "Альтернативний текст";
    ShapeVisible => "Show/Hide";
    ShapeLock => "Lock", "Заблокувати";
    ShapeSetDefault => "Set as Default Shape", "Зробити типовою фігурою";
    PictureCrop => "Crop", "Обітнути";
    PictureAdjust => "Corrections", "Корекція";
    PictureReset => "Reset Picture", "Відновити зображення";
    PictureChange => "Change Picture", "Змінити зображення";
    MediaOptions => "Playback", "Відтворення";
    SlideNew => "New Slide", "Новий слайд";
    SlideDuplicate => "Duplicate Slide", "Дублювати слайд";
    SlideDelete => "Delete Slide", "Видалити слайд";
    SlideMove => "Move Slide";
    SlideHide => "Hide Slide", "Приховати слайд";
    SlideLayout => "Layout", "Макет";
    SlideReset => "Reset", "Скинути";
    SlideNotes => "Notes", "Нотатки";
    SlideRename => "Rename Slide";
    SectionAdd => "Add Section", "Додати розділ";
    SectionRename => "Rename Section", "Перейменувати розділ";
    SectionRemove => "Remove Section", "Видалити розділ";
    SectionRemoveAll => "Remove All Sections", "Видалити всі розділи";
    SectionMove => "Move Section";
    SlideFromOutline => "Slides from Outline…", "Слайди зі структури…";
    SmartArtSetNodes => "Edit Diagram Text";
    SmartArtAddNode => "Add Shape", "Додати фігуру";
    SmartArtRemoveNode => "Remove Shape";
    SmartArtPromote => "Promote", "Підвищити рівень";
    SmartArtDemote => "Demote", "Знизити рівень";
    SmartArtLayout => "Change Layout";
    SmartArtFromText => "Convert to Diagram", "Перетворити на схему";
    SmartArtToText => "Convert to Text", "Перетворити на текст";
    SmartArtToShapes => "Convert to Shapes", "Перетворити на фігури";
    SmartArtPicture => "Insert Picture in Diagram";
    SmartArtStyle => "Diagram Styles", "Стилі схем";
    SmartArtColors => "Change Colors", "Змінити кольори";
    TableInsertRowAbove => "Insert Above";
    TableInsertRowBelow => "Insert Below";
    TableInsertColumnLeft => "Insert Left";
    TableInsertColumnRight => "Insert Right";
    TableDeleteRow => "Delete Rows", "Видалити рядки";
    TableDeleteColumn => "Delete Columns", "Видалити стовпці";
    TableMerge => "Merge Cells";
    TableSplit => "Split Cells";
    TableStyle => "Table Styles";
    TableOptions => "Table Style Options";
    TableCellFill => "Shading", "Заливка";
    TableBorders => "Borders", "Межі";
    TableCellMargins => "Cell Margins", "Поля клітинки";
    TableCellAlign => "Align Cell Text";
    TableDistributeRows => "Distribute Rows", "Розподілити рядки";
    TableDistributeColumns => "Distribute Columns", "Розподілити стовпці";
    TableColumnWidth => "Width", "Ширина";
    TableRowHeight => "Height", "Висота";
    TableDrawLine => "Draw Table", "Накреслити таблицю";
    TableEraseLine => "Table Eraser", "Гумка для таблиці";
    FontReplace => "Replace Fonts";
    TextSet => "Set Text";
    TransitionSet => "Transition";
    TransitionSound => "Sound";
    TransitionApplyAll => "Apply To All";
    InsertZoom => "Zoom", "Масштаб";
}
