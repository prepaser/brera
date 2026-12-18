#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct GraphicsSpec {
    pub command: crate::GraphicsCommand,
    pub minimum: usize,
    pub maximum: usize,
}

impl GraphicsSpec {
    pub const fn accepts(self, count: usize) -> bool {
        (count >= self.minimum && count <= self.maximum)
            && match self.command {
                crate::GraphicsCommand::Clear => matches!(count, 2 | 6),
                crate::GraphicsCommand::SpriteCreate => {
                    matches!(count, 2 | 6)
                }
                crate::GraphicsCommand::DrawText => matches!(count, 2 | 4),
                crate::GraphicsCommand::DrawSprite => matches!(count, 2 | 4 | 6 | 7),
                crate::GraphicsCommand::DrawGraphicsRotated => matches!(count, 3 | 5),
                _ => true,
            }
    }
}

pub(crate) fn parse(command: &str) -> Option<GraphicsSpec> {
    let (command, minimum, maximum) = match command {
        "GCREATE" => (crate::GraphicsCommand::Create, 3, 3),
        "GCREATEFROMFILE" => (crate::GraphicsCommand::CreateFromFile, 2, 3),
        "GLOAD" => (crate::GraphicsCommand::Load, 2, 2),
        "GSAVE" => (crate::GraphicsCommand::Save, 2, 2),
        "GCREATED" => (crate::GraphicsCommand::Created, 1, 1),
        "GDISPOSE" => (crate::GraphicsCommand::Dispose, 1, 1),
        "GCLEAR" => (crate::GraphicsCommand::Clear, 2, 6),
        "GSETBRUSH" => (crate::GraphicsCommand::SetBrush, 2, 2),
        "GFILLRECTANGLE" => (crate::GraphicsCommand::FillRectangle, 5, 5),
        "GSETPEN" => (crate::GraphicsCommand::SetPen, 3, 3),
        "GDASHSTYLE" => (crate::GraphicsCommand::SetDashStyle, 3, 3),
        "GDRAWLINE" => (crate::GraphicsCommand::DrawLine, 5, 5),
        "GDRAWG" => (crate::GraphicsCommand::DrawGraphics, 10, 11),
        "GDRAWGWITHMASK" => (crate::GraphicsCommand::DrawGraphicsMasked, 5, 5),
        "GDRAWGWITHROTATE" => (crate::GraphicsCommand::DrawGraphicsRotated, 3, 5),
        "GDRAWSPRITE" => (crate::GraphicsCommand::DrawSprite, 2, 7),
        "GSETFONT" => (crate::GraphicsCommand::SetFont, 3, 4),
        "GDRAWTEXT" => (crate::GraphicsCommand::DrawText, 2, 4),
        "GGETFONT" => (crate::GraphicsCommand::GetFont, 1, 1),
        "GGETFONTSIZE" => (crate::GraphicsCommand::GetFontSize, 1, 1),
        "GGETFONTSTYLE" => (crate::GraphicsCommand::GetFontStyle, 1, 1),
        "GGETTEXTSIZE" => (crate::GraphicsCommand::GetTextSize, 3, 4),
        "GGETCOLOR" => (crate::GraphicsCommand::GetColor, 3, 3),
        "GWIDTH" => (crate::GraphicsCommand::GetWidth, 1, 1),
        "GHEIGHT" => (crate::GraphicsCommand::GetHeight, 1, 1),
        "GGETBRUSH" => (crate::GraphicsCommand::GetBrush, 1, 1),
        "GGETPEN" => (crate::GraphicsCommand::GetPen, 1, 1),
        "GGETPENWIDTH" => (crate::GraphicsCommand::GetPenWidth, 1, 1),
        "GSETCOLOR" => (crate::GraphicsCommand::SetColor, 4, 4),
        "SPRITECREATE" => (crate::GraphicsCommand::SpriteCreate, 2, 6),
        "SPRITEDISPOSE" => (crate::GraphicsCommand::SpriteDispose, 1, 1),
        "SPRITEDISPOSEALL" => (crate::GraphicsCommand::SpriteDisposeAll, 1, 1),
        "SPRITESETPOS" => (crate::GraphicsCommand::SpriteSetPosition, 3, 3),
        "SPRITEMOVE" => (crate::GraphicsCommand::SpriteMove, 3, 3),
        "SPRITEANIMECREATE" => (crate::GraphicsCommand::SpriteAnimeCreate, 3, 3),
        "SPRITEANIMEADDFRAME" => (crate::GraphicsCommand::SpriteAnimeAddFrame, 9, 9),
        "SPRITEGETCOLOR" => (crate::GraphicsCommand::SpriteGetColor, 3, 3),
        "CBGCLEAR" => (crate::GraphicsCommand::CbgClear, 0, 0),
        "CBGCLEARBUTTON" => (crate::GraphicsCommand::CbgClearButton, 0, 0),
        "CBGREMOVEBMAP" => (crate::GraphicsCommand::CbgRemoveButtonMap, 0, 0),
        "CBGREMOVERANGE" => (crate::GraphicsCommand::CbgRemoveRange, 2, 2),
        "CBGSETBMAPG" => (crate::GraphicsCommand::CbgSetButtonMap, 1, 1),
        "CBGSETBUTTONSPRITE" => (crate::GraphicsCommand::CbgSetButtonSprite, 6, 7),
        "CBGSETG" => (crate::GraphicsCommand::CbgSetGraphics, 4, 4),
        "CBGSETSPRITE" => (crate::GraphicsCommand::CbgSetSprite, 4, 4),
        _ => return None,
    };
    Some(GraphicsSpec {
        command,
        minimum,
        maximum,
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn preserves_sparse_arities() {
        let spec = super::parse("GDRAWSPRITE").expect("GDRAWSPRITE");
        assert_eq!((spec.minimum, spec.maximum), (2, 7));
        assert!(spec.accepts(2));
        assert!(spec.accepts(7));
        assert!(!spec.accepts(3));
        assert!(super::parse("GUNKNOWN").is_none());
    }

    #[test]
    fn command_ranges_match_builtin_registry() {
        for name in ["GCLEAR", "GDRAWG", "GDRAWSPRITE"] {
            let spec = super::parse(name).expect("graphics command");
            let forms = crate::builtin(name)
                .expect("builtin registry entry")
                .forms
                .iter()
                .filter(|form| matches!(form.kind, crate::BuiltinKind::Command))
                .collect::<Vec<_>>();
            let minimum = forms
                .iter()
                .map(|form| usize::from(form.min_arity))
                .min()
                .expect("command form");
            let maximum = forms
                .iter()
                .map(|form| form.max_arity.map(usize::from).unwrap_or(usize::MAX))
                .max()
                .expect("command form");
            assert_eq!(spec.minimum, minimum, "{name}");
            assert_eq!(spec.maximum, maximum, "{name}");
        }
    }
}
