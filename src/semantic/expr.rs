use super::{analyzer::{Analyzer,Decl,Flow},model::*,types::nullability_diff,NullabilityErrorKind as N};
use crate::{ast::*,token::{PrimitiveType as P,Span}};
use SemanticType as T;
use SemanticErrorKind as E;

#[derive(Clone)]
pub(super) struct Value{
    pub ty:T,pub symbol:Option<SymbolId>,pub category:ValueCategory,pub whole_local:bool,
}
impl Value{
    fn value(ty:T)->Self{Self{ty,symbol:None,category:ValueCategory::Value,whole_local:false}}
    fn place(ty:T,symbol:Option<SymbolId>,mutable:bool,whole_local:bool)->Self{Self{ty,symbol,category:ValueCategory::Place{mutable},whole_local}}
    fn mutable(&self)->bool{matches!(self.category,ValueCategory::Place{mutable:true})}
    fn is_place(&self)->bool{matches!(self.category,ValueCategory::Place{..})}
}
pub(super) fn ungroup(mut expr:&Expr)->&Expr{while let ExprKind::Group(e)=&expr.kind{expr=e;}expr}
fn is_null(expr:&Expr)->bool{matches!(&ungroup(expr).kind,ExprKind::Literal(Literal{kind:LiteralKind::Null,..}))}
fn unsuffixed(expr:&Expr)->bool{matches!(&ungroup(expr).kind,ExprKind::Literal(Literal{kind:LiteralKind::Integer{suffix:None,..}|LiteralKind::Float{suffix:None},..}))}

impl Analyzer<'_>{
    pub(super) fn expression(&mut self,expr:&Expr,expected:Option<&T>,write:bool)->Value{
        let result=self.expression_inner(expr,expected,write);
        self.output.expressions.insert(expr.span,ExpressionInfo{ty:result.ty.clone(),symbol:result.symbol,category:result.category});
        result
    }
    fn expression_inner(&mut self,expr:&Expr,expected:Option<&T>,write:bool)->Value{
        match &expr.kind{
            ExprKind::Literal(l)=>Value::value(self.literal_type(l,expected,expr.span,false)),
            ExprKind::Name(path)=>self.name_value(path,write),
            ExprKind::Group(e)=>self.expression(e,expected,write),
            ExprKind::Tuple(xs)=>{
                let expected=if let Some(T::Tuple(ts))=expected{Some(ts)}else{None};
                Value::value(T::Tuple(xs.iter().enumerate().map(|(i,e)|self.expression(e,expected.and_then(|v|v.get(i)),false).ty).collect()))
            }
            ExprKind::Array(xs)=>self.array(xs,expected,expr.span),
            ExprKind::Unary{op,operand}=>self.unary(*op,operand,expected,expr.span),
            ExprKind::Binary{op,left,right}=>self.binary(*op,left,right,expected,expr.span),
            ExprKind::Assign{op,target,value}=>self.assign(*op,target,value,expr.span),
            ExprKind::Cast{value,target}=>self.cast(value,target,expr.span),
            ExprKind::Call{callee,args}=>self.call(callee,args,expr.span),
            ExprKind::Index{base,index}=>self.index(base,index,expr.span),
            ExprKind::Member{base,name}=>self.member(base,name,expr.span),
            ExprKind::SizeOf(ty)|ExprKind::AlignOf(ty)=>{
                let resolved=self.resolve_type(ty,&self.module.clone());
                self.value_type(&resolved,ty.span);Value::value(T::Primitive(P::Usize))
            }
        }
    }

    fn name_value(&mut self,path:&Path,write:bool)->Value{
        if path.kind.len()==1{
            if let Some(id)=self.local(&path.kind[0].kind){
                if !write&&self.flow.reachable&&!self.flow.initialized.contains(&id){
                    self.error(E::Uninitialized,path.span,format!("{} may be uninitialized",path.kind[0].kind),"read");
                }
                let symbol=&self.output.symbols[id.0];
                let mut ty=self.symbol_type(id);
                if !write&&self.flow.refined.contains(&id){
                    if let T::Pointer{mutable,target,..}=ty{ty=T::Pointer{mutable,nullability:Nullability::NonNull,target};}
                }
                return Value::place(ty,Some(id),symbol.mutable,true);
            }
        }
        let Some(id)=self.lookup(&self.module.clone(),path,E::UnknownName)else{return Value::value(T::Error);};
        let ty=self.resolve_decl(id);
        let s=&self.output.symbols[id.0];
        match s.kind{
            SymbolKind::Global|SymbolKind::Constant=>Value::place(ty,Some(id),s.mutable,false),
            SymbolKind::Function|SymbolKind::Method|SymbolKind::EnumVariant=>{
                if matches!(self.decls[id.0],Some(Decl::TraitMethod(_))){
                    self.error(E::InvalidTrait,path.span,"trait method dispatch is not implemented; call a concrete inherent function","call");
                    return Value::value(T::Error);
                }
                if matches!(self.decls[id.0],Some(Decl::Variant(_,Variant{payload:VariantPayload::Record(_),..}))){
                    self.error(E::InvalidType,path.span,"record variant construction is not implemented","value");
                    return Value::value(T::Error);
                }
                Value{ty,symbol:Some(id),category:ValueCategory::Value,whole_local:false}
            }
            _=>{self.error(E::InvalidType,path.span,format!("{} is not a value",s.qualified_name),"expression");Value::value(T::Error)}
        }
    }

    fn array(&mut self,xs:&[Expr],expected:Option<&T>,span:Span)->Value{
        let hint=match expected{Some(T::Array{element,..})|Some(T::Slice(element))=>Some((**element).clone()),_=>None};
        let mut element=hint.clone();
        let mut values=Vec::new();
        for x in xs{
            let value=self.expression(x,element.as_ref().filter(|t|**t!=T::Null),false).ty;
            if hint.is_none(){
                element=match (element.take(),&value){
                    (None,_)=>Some(value.clone()),
                    (Some(T::Null),T::Pointer{mutable,target,..})=>Some(T::Pointer{mutable:*mutable,nullability:Nullability::Nullable,target:target.clone()}),
                    (Some(T::Pointer{mutable,target,..}),T::Null)=>Some(T::Pointer{mutable,nullability:Nullability::Nullable,target}),
                    (Some(T::Pointer{mutable:m,target:t,..}),T::Pointer{mutable:n,target:u,nullability:Nullability::Nullable}) if m==*n&&t==*u=>
                        Some(T::Pointer{mutable:m,nullability:Nullability::Nullable,target:t}),
                    (Some(t),_)=>Some(t),
                };
            }
            values.push((x.span,value));
        }
        let Some(element)=element.filter(|t|*t!=T::Null)else{
            self.error(E::CannotInfer,span,"cannot infer array element type","array");return Value::value(T::Error);
        };
        for (s,t) in values{self.require(&element,&t,s,"array element");}
        Value::value(T::Array{element:Box::new(element),length:xs.len() as u128})
    }

    fn unary(&mut self,op:UnaryOp,operand:&Expr,expected:Option<&T>,span:Span)->Value{
        if op==UnaryOp::Negative{
            if let ExprKind::Literal(l)=&operand.kind{
                if matches!(l.kind,LiteralKind::Integer{..}){
                    let ty=self.literal_type(l,expected,span,true);
                    self.output.expressions.insert(operand.span,ExpressionInfo{ty:ty.clone(),symbol:None,category:ValueCategory::Value});
                    return Value::value(ty);
                }
            }
        }
        let hint=match op{UnaryOp::Positive|UnaryOp::Negative|UnaryOp::BitNot=>expected,UnaryOp::Not=>Some(&T::BOOL),_=>None};
        let v=self.expression(operand,hint,false);
        if v.ty.is_error(){return Value::value(T::Error);}
        match op{
            UnaryOp::Dereference=>self.deref(v,operand.span),
            UnaryOp::AddressOf|UnaryOp::AddressOfMut=>{
                if !v.is_place(){self.error(E::NotAssignable,operand.span,"address-of requires a place","address-of");return Value::value(T::Error);}
                let mutable=op==UnaryOp::AddressOfMut;
                if mutable&&!v.mutable(){
                    if v.ty.is_pointer(){self.null_error(N::MutableBorrowOfImmutablePointer,operand.span,"mutable borrow");}
                    else{self.error(E::ImmutableAssignment,operand.span,"cannot mutably borrow an immutable place","address-of");}
                }
                // Flow refinement describes the loaded value, not the storage
                // layout. Borrowing the slot must retain its declared type.
                let target=if v.whole_local{v.symbol.map(|id|self.symbol_type(id)).unwrap_or(v.ty)}else{v.ty};
                Value::value(T::Reference{mutable,target:Box::new(target)})
            }
            UnaryOp::Volatile=>{
                if !v.is_place(){self.error(E::InvalidOperator,span,"volatile requires an addressable place","volatile");}
                self.require_unsafe(span,"volatile access");
                v
            }
            _=>{
                let valid=match op{
                    UnaryOp::Positive=>v.ty.is_number(),
                    UnaryOp::Negative=>v.ty.is_float()||matches!(v.ty,T::Primitive(p) if super::constant::int_width(p,self.options.pointer_bits).is_some_and(|(_,s)|s)),
                    UnaryOp::Not=>v.ty==T::BOOL,
                    UnaryOp::BitNot=>v.ty.is_integer(),_=>false,
                };
                if valid{Value::value(v.ty)}else{self.error(E::InvalidOperator,span,format!("{op:?} is not defined for {}",v.ty),"unary operator");Value::value(T::Error)}
            }
        }
    }

    fn hint(&mut self,expr:&Expr)->Option<T>{
        match &ungroup(expr).kind{
            ExprKind::Literal(l)=>match l.kind{LiteralKind::Integer{suffix:Some(p),..}|LiteralKind::Float{suffix:Some(p)}=>Some(T::Primitive(p)),_=>None},
            ExprKind::Name(path) if path.kind.len()==1=>self.local(&path.kind[0].kind).map(|id|self.symbol_type(id)),
            _=>None,
        }
    }

    fn binary(&mut self,op:BinaryOp,left:&Expr,right:&Expr,expected:Option<&T>,span:Span)->Value{
        use BinaryOp::*;
        if matches!(op,LogicalAnd|LogicalOr){
            let a=self.expression(left,Some(&T::BOOL),false).ty;
            self.require(&T::BOOL,&a,left.span,"logical operand");
            let before=self.flow.clone();
            self.refine(left,op==LogicalAnd);
            let b=self.expression(right,Some(&T::BOOL),false).ty;
            self.require(&T::BOOL,&b,right.span,"logical operand");
            self.flow=Flow::merge(before,self.flow.clone());
            return Value::value(T::BOOL);
        }
        let h=if unsuffixed(left){
            expected.filter(|t|t.is_number()).cloned().or_else(||self.hint(right).filter(T::is_number))
        }else{expected.filter(|t|t.is_number()).cloned()};
        let a=self.expression(left,h.as_ref(),false).ty;
        let hint=if a.is_number(){Some(&a)}else{None};
        let b=self.expression(right,hint,false).ty;
        if a.is_error()||b.is_error(){return Value::value(T::Error);}
        let valid=match op{
            Add|Subtract|Multiply|Divide=>a.is_number()&&a==b,
            Remainder|BitAnd|BitOr|BitXor|ShiftLeft|ShiftRight=>a.is_integer()&&a==b,
            Less|LessEqual|Greater|GreaterEqual=>a==b&&(a.is_number()||a==T::Primitive(P::Char)),
            Equal|NotEqual=> (a==b&&(a.is_number()||matches!(&a,T::Primitive(P::Bool|P::Char|P::Str)|T::Pointer{..}|T::Reference{..})))
                || matches!((&a,&b),(T::Pointer{..},T::Null)|(T::Null,T::Pointer{..}))
                || matches!((&a,&b),(T::Pointer{target:a,..},T::Pointer{target:b,..}) if a==b),
            Range|RangeInclusive=>a.is_integer()&&a==b,
            _=>false,
        };
        if !valid{
            self.error(if a!=b {E::TypeMismatch}else{E::InvalidOperator},span,format!("{op:?} is not defined for {a} and {b}"),"binary operator");
            return Value::value(T::Error);
        }
        if matches!(op,Equal|NotEqual|Less|LessEqual|Greater|GreaterEqual){Value::value(T::BOOL)}
        else if matches!(op,Range|RangeInclusive){Value::value(T::Range(Box::new(a)))}
        else{Value::value(a)}
    }

    fn assign(&mut self,op:AssignOp,target:&Expr,value:&Expr,span:Span)->Value{
        let v=self.expression(target,None,op==AssignOp::Assign);
        let rhs=self.expression(value,Some(&v.ty),false).ty;
        if !v.ty.is_error(){
            let local=v.symbol.filter(|_|v.whole_local);
            let late=local.is_some_and(|id|op==AssignOp::Assign
                && !self.flow.maybe_initialized.contains(&id)
                && self.loop_stack.len()<=*self.local_loop_depth.get(&id).unwrap_or(&0));
            if !v.is_place(){self.error(E::NotAssignable,target.span,"assignment target is not a place","assignment");}
            else if !v.mutable()&&!late{self.error(E::ImmutableAssignment,target.span,"cannot assign to an immutable place","assignment");}
            if op!=AssignOp::Assign{
                let valid=match op{AssignOp::Add|AssignOp::Subtract|AssignOp::Multiply|AssignOp::Divide=>v.ty.is_number(),_=>v.ty.is_integer()};
                if !valid{self.error(E::InvalidOperator,span,format!("{op:?} is not defined for {}",v.ty),"compound assignment");}
            }
            self.require(&v.ty,&rhs,value.span,"assignment");
            if let Some(id)=local{self.flow.initialize(id);self.flow.refined.remove(&id);}
        }
        Value::value(v.ty)
    }

    fn cast(&mut self,value:&Expr,target:&Type,span:Span)->Value{
        let expected=self.resolve_type(target,&self.module.clone());
        let actual=self.expression(value,None,false).ty;
        if actual.is_error()||expected.is_error(){return Value::value(T::Error);}
        let mut valid=actual==expected || (actual.is_number()&&expected.is_number())
            || (actual==T::Primitive(P::Char)&&expected==T::Primitive(P::U32));
        match (&expected,&actual){
            (T::Pointer{nullability:Nullability::Nullable,..},T::Null)=>valid=true,
            (T::Pointer{nullability:Nullability::NonNull,..}|T::Reference{..},T::Null)=>{self.null_error(N::NullNotAllowed,value.span,"cast");return Value::value(expected);}
            (T::Pointer{nullability:Nullability::Nullable,..},actual) if actual.is_integer()=>valid=true,
            (T::Pointer{nullability:Nullability::NonNull,..},actual) if actual.is_integer()=>{
                self.null_error(N::CannotProveNonNull,value.span,"integer-to-pointer cast");return Value::value(expected);
            }
            (T::Pointer{nullability:Nullability::NonNull,..},T::Pointer{nullability:Nullability::Nullable,..})=>{
                self.null_error(N::NullableToNonNull,value.span,"cast");return Value::value(expected);
            }
            (T::Pointer{mutable:m,target:a,..},T::Pointer{mutable:n,target:b,..}|T::Reference{mutable:n,target:b})=>{
                if nullability_diff(a,b){self.null_error(N::NestedNullabilityMismatch,value.span,"cast");return Value::value(expected);}
                if !*m||*n{
                    valid=true;
                    if a!=b{self.require_unsafe(span,"reinterpret pointer pointee type");}
                }
            }
            (T::Primitive(P::Usize|P::Isize),T::Pointer{..}|T::Reference{..})=>valid=true,
            _=>{}
        }
        if !valid{self.error(E::InvalidCast,span,format!("cannot cast {actual} to {expected}"),"cast");return Value::value(T::Error);}
        Value::value(expected)
    }

    fn call(&mut self,callee:&Expr,args:&[Expr],span:Span)->Value{
        let v=self.expression(callee,None,false);
        let label=v.symbol.map(|id|self.output.symbols[id.0].name.clone()).unwrap_or_else(||"<expression>".to_owned());
        let T::Function(sig)=v.ty else{
            if !v.ty.is_error(){self.error(E::NotCallable,callee.span,format!("{} is not callable",v.ty),"call");}
            for arg in args{
                let ty=self.expression(arg,None,false).ty;
                if ty.contains_pointer(){self.null_error(N::UnresolvedPointerCall,arg.span,&label);}
            }
            return Value::value(T::Error);
        };
        if args.len()<sig.params.len()||(!sig.variadic&&args.len()!=sig.params.len()){
            self.error(E::ArgumentCount,span,format!("{} expects {}{} arguments, found {}",label,if sig.variadic{"at least "}else{""},sig.params.len(),args.len()),"call");
        }
        if sig.is_unsafe{self.require_unsafe(span,"unsafe function call");}
        for (i,arg) in args.iter().enumerate(){
            let expected=sig.params.get(i);
            let actual=self.expression(arg,expected,false).ty;
            if let Some(expected)=expected{
                let context=format!("argument {} of {}",i+1,label);
                if actual.is_error()&&matches!(expected,T::Pointer{nullability:Nullability::NonNull,..}|T::Reference{..}){
                    self.null_error(N::CannotProveNonNull,arg.span,&context);
                }else{self.require(expected,&actual,arg.span,&context);}
            }else if actual==T::Null{self.null_error(N::UntypedNull,arg.span,"untyped argument");}
        }
        Value::value(*sig.result)
    }

    fn deref(&mut self,v:Value,span:Span)->Value{
        match v.ty{
            T::Pointer{mutable,nullability,target}=>{
                if nullability==Nullability::Nullable{self.null_error(N::NullableDereference,span,"pointer access");}
                self.value_type(&target,span);Value::place(*target,None,mutable,false)
            }
            T::Reference{mutable,target}=>Value::place(*target,None,mutable,false),
            T::Null=>{self.null_error(N::NullableDereference,span,"pointer access");Value::value(T::Error)}
            T::Error=>Value::value(T::Error),
            ty=>{self.error(E::InvalidOperator,span,format!("cannot dereference {ty}"),"dereference");Value::value(T::Error)}
        }
    }

    fn index(&mut self,base:&Expr,index:&Expr,span:Span)->Value{
        let mut base_value=self.expression(base,None,false);
        let index_type=self.expression(index,Some(&T::Primitive(P::Usize)),false).ty;
        if !index_type.is_integer()&&!index_type.is_error(){self.error(E::TypeMismatch,index.span,"index must have integer type","indexing");}
        if matches!(base_value.ty,T::Pointer{..}|T::Reference{..}|T::Null){
            let ref_to_array=matches!(&base_value.ty,T::Reference{target,..} if matches!(target.as_ref(),T::Array{..}|T::Slice(_)));
            base_value=self.deref(base_value,base.span);
            if !ref_to_array{return base_value;}
        }
        let mutable=base_value.mutable();
        let is_place=base_value.is_place();
        match base_value.ty{
            T::Array{element,length}=>{
                if let ExprKind::Literal(l)=&ungroup(index).kind{
                    if super::constant::magnitude(l).is_some_and(|n|n>=length){self.error(E::InvalidOperator,index.span,format!("constant index is out of bounds for array length {length}"),"indexing");}
                }
                if is_place{Value::place(*element,None,mutable,false)}else{Value::value(*element)}
            }
            T::Slice(element)=>if is_place{Value::place(*element,None,mutable,false)}else{Value::value(*element)},
            T::Error=>Value::value(T::Error),
            t=>{self.error(E::InvalidOperator,span,format!("cannot index {t}"),"indexing");Value::value(T::Error)}
        }
    }

    fn member(&mut self,base:&Expr,name:&Name,span:Span)->Value{
        let mut v=self.expression(base,None,false);
        if v.ty.is_pointer()||v.ty==T::Null{v=self.deref(v,base.span);}
        if v.ty.is_error(){return Value::value(T::Error);}
        let T::Named{id,..}=v.ty.clone()else{self.error(E::UnknownMember,name.span,format!("{} has no field {}",v.ty,name.kind),"member");return Value::value(T::Error);};
        if self.output.symbols[id.0].kind==SymbolKind::Union{self.require_unsafe(span,"union field access");}
        let field=self.fields.get(&id).and_then(|fs|fs.iter().copied().find(|f|self.output.symbols[f.0].name==name.kind));
        let Some(field)=field else{self.error(E::UnknownMember,name.span,format!("{} has no field {}",v.ty,name.kind),"member");return Value::value(T::Error);};
        if !self.visible(field,&self.module){self.error(E::PrivateSymbol,name.span,format!("field {} is private",name.kind),"member");}
        let ty=self.resolve_decl(field);
        if v.is_place(){Value::place(ty,Some(field),v.mutable(),false)}else{Value{ty,symbol:Some(field),category:ValueCategory::Value,whole_local:false}}
    }

    pub fn require_unsafe(&mut self,span:Span,context:&str){
        if self.unsafe_depth==0{self.error(E::UnsafeRequired,span,"operation requires an unsafe block or unsafe function",context);}
    }
    pub fn refine(&mut self,expr:&Expr,truth:bool){
        let ExprKind::Binary{op,left,right}=&ungroup(expr).kind else{return;};
        if (*op==BinaryOp::NotEqual&&truth)||(*op==BinaryOp::Equal&&!truth){
            let p=if is_null(left){right}else if is_null(right){left}else{return;};
            if let ExprKind::Name(path)=&ungroup(p).kind{
                if path.kind.len()==1{
                    if let Some(id)=self.local(&path.kind[0].kind){
                        if !self.output.symbols[id.0].mutable&&self.flow.initialized.contains(&id)&&self.symbol_type(id).is_nullable(){self.flow.refined.insert(id);}
                    }
                }
            }
        }else if (*op==BinaryOp::LogicalAnd&&truth)||(*op==BinaryOp::LogicalOr&&!truth){
            self.refine(left,truth);self.refine(right,truth);
        }
    }
}
