use super::*;

pub(super) fn graphics_argument_guard(
    builtin: u32,
    argument_count: usize,
    values: &[Value],
) -> Option<(HostRequest, HostContinuation, Option<bool>, i64)> {
    use builtin_id as id;

    if values.is_empty() || values.len() >= argument_count {
        return None;
    }
    let valid_arity = match builtin {
        id::GCLEAR => matches!(argument_count, 2 | 6),
        id::GCREATE | id::GGETCOLOR | id::GSETPEN | id::GDASHSTYLE => argument_count == 3,
        id::GCREATEFROMFILE => matches!(argument_count, 2 | 3),
        id::GDRAWG => matches!(argument_count, 10 | 35),
        id::GDRAWGWITHROTATE => matches!(argument_count, 3 | 5),
        id::GROTATE => matches!(argument_count, 2 | 4),
        id::GDRAWSPRITE => matches!(argument_count, 2 | 4 | 6 | 31),
        id::GDRAWGWITHMASK | id::GDRAWLINE | id::GFILLRECTANGLE => argument_count == 5,
        id::GDRAWTEXT => matches!(argument_count, 2 | 4),
        id::GSETFONT => matches!(argument_count, 3 | 4),
        id::GSETBRUSH => argument_count == 2,
        id::SPRITECREATE => matches!(argument_count, 2 | 6),
        id::GSETCOLOR | id::CBGSETG | id::CBGSETSPRITE => argument_count == 4,
        id::CBGSETBUTTONSPRITE => matches!(argument_count, 6 | 7),
        id::SPRITEANIMECREATE | id::SPRITEMOVE | id::SPRITESETPOS | id::SPRITEGETCOLOR => {
            argument_count == 3
        }
        id::SPRITEANIMEADDFRAME => argument_count == 9,
        _ => false,
    };
    if !valid_arity {
        return None;
    }
    let index = values.len() - 1;
    let sprite = matches!(
        (builtin, index),
        (
            id::SPRITECREATE
                | id::SPRITEANIMECREATE
                | id::SPRITEANIMEADDFRAME
                | id::SPRITEMOVE
                | id::SPRITESETPOS
                | id::SPRITEGETCOLOR
                | id::CBGSETSPRITE,
            0
        ) | (id::GDRAWSPRITE, 1)
    );
    let graphics = match builtin {
        id::SPRITECREATE | id::SPRITEANIMEADDFRAME => index == 1,
        id::GDRAWG | id::GDRAWGWITHROTATE => index < 2,
        id::GDRAWGWITHMASK => index < 3,
        id::CBGSETBUTTONSPRITE => false,
        id::SPRITEANIMECREATE
        | id::SPRITEMOVE
        | id::SPRITESETPOS
        | id::SPRITEGETCOLOR
        | id::CBGSETSPRITE => false,
        _ => index == 0,
    };
    let failure = if matches!(builtin, id::GGETCOLOR | id::SPRITEGETCOLOR) {
        -1
    } else {
        0
    };
    if builtin == id::CBGSETBUTTONSPRITE && matches!(index, 1 | 2) {
        return Some((
            HostRequest::SpriteCreated {
                name: values[index].as_string(),
                retained_sprites: None,
                animation_only: None,
            },
            HostContinuation::ExpressionSpriteCreatedCapture,
            None,
            failure,
        ));
    }
    if sprite {
        let name = values[index].as_string();
        let creating = matches!(builtin, id::SPRITECREATE | id::SPRITEANIMECREATE);
        let expect_created = !creating || name.is_empty();
        Some((
            HostRequest::SpriteCreated {
                name,
                retained_sprites: None,
                animation_only: (builtin == id::SPRITEANIMEADDFRAME).then_some(true),
            },
            if creating {
                HostContinuation::ExpressionSpriteCreated
            } else {
                HostContinuation::ExpressionSpriteCreatedCapture
            },
            Some(expect_created),
            failure,
        ))
    } else if graphics {
        Some((
            HostRequest::Graphics {
                command: GraphicsCommand::Created,
                arguments: vec![values[index].clone()],
                sprite_identity: None,
                selected_sprite_identity: None,
                retained_sprites: None,
            },
            HostContinuation::ExpressionGraphics,
            Some(!matches!(builtin, id::GCREATE | id::GCREATEFROMFILE)),
            failure,
        ))
    } else {
        None
    }
}

pub(super) fn statement_graphics_argument_guard(
    command: GraphicsCommand,
    argument_count: usize,
    values: &[Value],
) -> Option<(HostRequest, HostContinuation, Option<bool>, i64)> {
    let builtin = match command {
        GraphicsCommand::Create => builtin_id::GCREATE,
        GraphicsCommand::CreateFromFile => builtin_id::GCREATEFROMFILE,
        GraphicsCommand::Clear => builtin_id::GCLEAR,
        GraphicsCommand::SetPen => builtin_id::GSETPEN,
        GraphicsCommand::SetDashStyle => builtin_id::GDASHSTYLE,
        GraphicsCommand::DrawGraphics => builtin_id::GDRAWG,
        GraphicsCommand::DrawGraphicsMasked => builtin_id::GDRAWGWITHMASK,
        GraphicsCommand::DrawGraphicsRotated if matches!(argument_count, 2 | 4) => {
            builtin_id::GROTATE
        }
        GraphicsCommand::DrawGraphicsRotated => builtin_id::GDRAWGWITHROTATE,
        GraphicsCommand::DrawSprite => builtin_id::GDRAWSPRITE,
        GraphicsCommand::SetFont => builtin_id::GSETFONT,
        GraphicsCommand::DrawText => builtin_id::GDRAWTEXT,
        GraphicsCommand::GetColor => builtin_id::GGETCOLOR,
        GraphicsCommand::SetBrush => builtin_id::GSETBRUSH,
        GraphicsCommand::FillRectangle => builtin_id::GFILLRECTANGLE,
        GraphicsCommand::SetColor => builtin_id::GSETCOLOR,
        GraphicsCommand::SpriteCreate => builtin_id::SPRITECREATE,
        GraphicsCommand::SpriteSetPosition => builtin_id::SPRITESETPOS,
        GraphicsCommand::SpriteMove => builtin_id::SPRITEMOVE,
        GraphicsCommand::SpriteAnimeCreate => builtin_id::SPRITEANIMECREATE,
        GraphicsCommand::SpriteAnimeAddFrame => builtin_id::SPRITEANIMEADDFRAME,
        GraphicsCommand::SpriteGetColor => builtin_id::SPRITEGETCOLOR,
        GraphicsCommand::CbgSetSprite => builtin_id::CBGSETSPRITE,
        GraphicsCommand::CbgSetButtonSprite => builtin_id::CBGSETBUTTONSPRITE,
        GraphicsCommand::CbgSetGraphics => builtin_id::CBGSETG,
        _ => return None,
    };
    graphics_argument_guard(builtin, argument_count, values)
}
