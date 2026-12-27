use crate::{ast::{Literal,LiteralKind},semantic::SemanticType as T,PrimitiveType as P,Radix,Span};
use super::{Constant,IrDiagnostic};

pub(super) fn integer_width(p:P,pointer:u32)->Option<u32>{
    Some(match p{P::I8|P::U8=>8,P::I16|P::U16=>16,P::I32|P::U32=>32,P::I64|P::U64=>64,P::I128|P::U128=>128,P::Isize|P::Usize=>pointer,_=>return None})
}
pub(super) fn mask(width:u32)->u128{if width==128{u128::MAX}else{(1u128<<width)-1}}
pub(super) fn decode(l:&Literal,ty:&T,pointer:u32,negative:bool,span:Span)->Result<Constant,IrDiagnostic>{
    let error=||IrDiagnostic::lower(span,format!("cannot encode literal {} as {ty}",l.text));
    match l.kind{
        LiteralKind::Integer{radix,suffix}=>{
            let T::Primitive(p)=ty else{return Err(error());};
            let width=integer_width(*p,pointer).ok_or_else(error)?;
            let text=l.text.as_str();
            let text=if let Some(s)=suffix{text.strip_suffix(s.spelling()).ok_or_else(error)?}else{text};
            let text=if radix==Radix::Decimal{text}else{text.get(2..).ok_or_else(error)?};
            let n=u128::from_str_radix(&text.replace('_',""),radix.base()).map_err(|_|error())?;
            if n>mask(width){return Err(error());}
            let bits=if negative{0u128.wrapping_sub(n)&mask(width)}else{n};
            Ok(Constant::Integer(bits))
        }
        LiteralKind::Float{suffix}=>{
            let text=if let Some(s)=suffix{l.text.strip_suffix(s.spelling()).ok_or_else(error)?}else{&l.text};
            let text=text.replace('_',"");
            match ty{
                T::Primitive(P::F32)=>{let f=text.parse::<f32>().map_err(|_|error())?;Ok(Constant::Float32((if negative{-f}else{f}).to_bits()))}
                T::Primitive(P::F64)=>{let f=text.parse::<f64>().map_err(|_|error())?;Ok(Constant::Float64((if negative{-f}else{f}).to_bits()))}
                _=>Err(error())
            }
        }
        LiteralKind::Boolean(b)=>Ok(Constant::Bool(b)),
        LiteralKind::Null=>Ok(Constant::Null),
        LiteralKind::String|LiteralKind::Character=>{
            let decoded=quoted(&l.text).ok_or_else(error)?;
            if l.kind==LiteralKind::String{Ok(Constant::String(decoded))}
            else{let mut chars=decoded.chars();let c=chars.next().ok_or_else(error)?;if chars.next().is_some(){Err(error())}else{Ok(Constant::Char(c))}}
        }
    }
}
pub(super) fn quoted(text:&str)->Option<String>{
    let inner=text.get(1..text.len().checked_sub(1)?)?;
    let mut chars=inner.chars();let mut result=String::new();
    while let Some(c)=chars.next(){
        if c!='\\'{result.push(c);continue;}
        let escaped=match chars.next()?{
            'n'=>'\n','r'=>'\r','t'=>'\t','0'=>'\0','\\'=>'\\','\''=>'\'','"'=>'"',
            'x'=>{let a=chars.next()?.to_digit(16)?;let b=chars.next()?.to_digit(16)?;char::from_u32(a*16+b)?}
            'u'=>{if chars.next()?!='{'{return None;}let mut n=0u32;let mut count=0;
                loop{let c=chars.next()?;if c=='}'{break;}n=n.checked_mul(16)?.checked_add(c.to_digit(16)?)?;count+=1;if count>6{return None;}}
                if count==0{return None;}char::from_u32(n)?}
            _=>return None
        };result.push(escaped);
    }
    Some(result)
}
