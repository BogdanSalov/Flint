//! Literal bounds and a small checked integer constant evaluator.
use super::{analyzer::{Analyzer,Decl}, model::{SemanticErrorKind as E,SemanticType as T,SymbolId,SymbolKind}};
use crate::{ast::*,token::{PrimitiveType as P,Radix}};
use std::collections::HashSet;

pub(super) fn magnitude(literal:&Literal)->Option<u128>{
    let LiteralKind::Integer{radix,suffix}=literal.kind else{return None;};
    let mut text=literal.text.as_str();
    if let Some(suffix)=suffix{text=text.strip_suffix(suffix.spelling())?;}
    if radix!=Radix::Decimal{text=text.get(2..)?;}
    let text=text.replace('_',"");
    u128::from_str_radix(&text,radix.base()).ok()
}
pub(super) fn int_width(p:P,pointer:u32)->Option<(u32,bool)>{
    Some(match p{
        P::I8=>(8,true),P::I16=>(16,true),P::I32=>(32,true),P::I64=>(64,true),P::I128=>(128,true),P::Isize=>(pointer,true),
        P::U8=>(8,false),P::U16=>(16,false),P::U32=>(32,false),P::U64=>(64,false),P::U128=>(128,false),P::Usize=>(pointer,false),_=>return None
    })
}
fn fits(value:u128,p:P,pointer:u32,negative:bool)->bool{
    let Some((bits,signed))=int_width(p,pointer) else{return false;};
    if negative&&!signed{return false;}
    let max=if signed {
        if negative{1u128<<(bits-1)}else{(1u128<<(bits-1))-1}
    }else if bits==128{u128::MAX}else{(1u128<<bits)-1};
    value<=max
}
impl Analyzer<'_>{
    pub(super) fn literal_type(&mut self,literal:&Literal,expected:Option<&T>,span:crate::Span,negative:bool)->T{
        let result=match literal.kind{
            LiteralKind::Integer{suffix,..}=>{
                let p=suffix.or_else(||match expected{Some(T::Primitive(p)) if p.is_integer()=>Some(*p),_=>None}).unwrap_or(P::I32);
                if !magnitude(literal).is_some_and(|n|fits(n,p,self.options.pointer_bits,negative)){
                    self.error(E::InvalidLiteral,span,format!("integer literal does not fit {}",p.spelling()),"literal");
                    return T::Error;
                }
                T::Primitive(p)
            }
            LiteralKind::Float{suffix}=>{
                let p=suffix.or_else(||match expected{Some(T::Primitive(p)) if p.is_float()=>Some(*p),_=>None}).unwrap_or(P::F64);
                let text=if let Some(s)=suffix{literal.text.strip_suffix(s.spelling()).unwrap_or(&literal.text)}else{&literal.text};
                let text=text.replace('_',"");
                let valid=if p==P::F32{text.parse::<f32>().is_ok_and(|n|n.is_finite())}else{text.parse::<f64>().is_ok_and(|n|n.is_finite())};
                if !valid{self.error(E::InvalidLiteral,span,format!("floating-point literal does not fit {}",p.spelling()),"literal");return T::Error;}
                T::Primitive(p)
            }
            LiteralKind::Boolean(_)=>T::BOOL,LiteralKind::Character=>T::Primitive(P::Char),LiteralKind::String=>T::Primitive(P::Str),
            LiteralKind::Null=>T::Null,
        };
        result
    }

    pub fn const_int(&mut self,expr:&Expr,module:&[String],seen:&mut HashSet<SymbolId>,depth:usize)->Option<i128>{
        if depth>=64{return None;}
        let d=depth+1;
        match &expr.kind{
            ExprKind::Literal(l)=>{
                let n=magnitude(l)?;
                if let LiteralKind::Integer{suffix:Some(p),..}=l.kind {if !fits(n,p,self.options.pointer_bits,false){return None;}}
                i128::try_from(n).ok()
            }
            ExprKind::Group(e)=>self.const_int(e,module,seen,d),
            ExprKind::Unary{op:UnaryOp::Negative,operand}=>{
                if let ExprKind::Literal(l)=&operand.kind {
                    let n=magnitude(l)?;
                    if let LiteralKind::Integer{suffix:Some(p),..}=l.kind{if !fits(n,p,self.options.pointer_bits,true){return None;}}
                    if n==1u128<<127{return Some(i128::MIN);}
                    return i128::try_from(n).ok()?.checked_neg();
                }
                self.const_int(operand,module,seen,d)?.checked_neg()
            }
            ExprKind::Unary{op:UnaryOp::Positive,operand}=>self.const_int(operand,module,seen,d),
            ExprKind::Unary{op:UnaryOp::BitNot,operand}=>Some(!self.const_int(operand,module,seen,d)?),
            ExprKind::Binary{op,left,right}=>{
                let a=self.const_int(left,module,seen,d)?;let b=self.const_int(right,module,seen,d)?;
                match op{
                    BinaryOp::Add=>a.checked_add(b),BinaryOp::Subtract=>a.checked_sub(b),BinaryOp::Multiply=>a.checked_mul(b),
                    BinaryOp::Divide=>a.checked_div(b),BinaryOp::Remainder=>a.checked_rem(b),
                    BinaryOp::ShiftLeft=>{let n=u32::try_from(b).ok()?;let v=a.checked_shl(n)?;if v.checked_shr(n)==Some(a){Some(v)}else{None}},
                    BinaryOp::ShiftRight=>a.checked_shr(u32::try_from(b).ok()?),
                    BinaryOp::BitAnd=>Some(a&b),BinaryOp::BitOr=>Some(a|b),BinaryOp::BitXor=>Some(a^b),_=>None
                }
            }
            ExprKind::Name(path)=>{
                if path.kind.len()==1{
                    if let Some(id)=self.local(&path.kind[0].kind){return self.local_constants.get(&id).copied();}
                }
                let id=self.lookup(module,path,E::UnknownName)?;
                if !seen.insert(id){return None;}
                let found=if let Some(Decl::Global(b))=self.decls[id.0]{
                    if b.storage==Storage::Const{
                        let m=self.modules[id.0].clone();
                        b.initializer.as_ref().and_then(|e|self.const_int(e,&m,seen,d))
                    }else{None}
                }else{None};
                seen.remove(&id);found
            }
            _=>None,
        }
    }

    pub fn is_constant(&mut self,expr:&Expr,module:&[String],seen:&mut HashSet<SymbolId>,depth:usize)->bool{
        if depth>=64{return false;}
        let d=depth+1;
        match &expr.kind{
            ExprKind::Literal(_)|ExprKind::SizeOf(_)|ExprKind::AlignOf(_)=>true,
            ExprKind::Group(e)|ExprKind::Cast{value:e,..}=>self.is_constant(e,module,seen,d),
            ExprKind::Unary{op,operand}=>matches!(op,UnaryOp::Positive|UnaryOp::Negative|UnaryOp::Not|UnaryOp::BitNot)&&self.is_constant(operand,module,seen,d),
            ExprKind::Binary{left,right,..}=>self.is_constant(left,module,seen,d)&&self.is_constant(right,module,seen,d),
            ExprKind::Tuple(v)|ExprKind::Array(v)=>v.iter().all(|e|self.is_constant(e,module,seen,d)),
            ExprKind::Name(path)=>{
                if path.kind.len()==1{
                    if let Some(id)=self.local(&path.kind[0].kind){return self.output.symbols[id.0].kind==SymbolKind::Constant;}
                }
                let Some(id)=self.lookup(module,path,E::UnknownName) else{return false;};
                if !seen.insert(id){return false;}
                let result=match self.decls[id.0]{
                    Some(Decl::Global(b)) if b.storage==Storage::Const=>{
                        let m=self.modules[id.0].clone();b.initializer.as_ref().is_some_and(|e|self.is_constant(e,&m,seen,d))
                    }
                    Some(Decl::Function(_))=>true,
                    Some(Decl::Variant(_,v)) if matches!(v.payload,VariantPayload::Unit)=>true,
                    _=>false
                };
                seen.remove(&id);result
            }
            _=>false
        }
    }
}
