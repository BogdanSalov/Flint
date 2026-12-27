//! Target-independent, typed control-flow IR. SSA temporaries and block
//! parameters coexist with explicit addressable slots; no ABI layout is assumed.
use crate::{ast::{BinaryOp, UnaryOp, Storage, Visibility}, semantic::{FunctionType,SemanticType,SymbolId,SemanticOptions}, Span};

#[derive(Debug,Clone,Copy,PartialEq,Eq,Hash,PartialOrd,Ord)]
pub struct ValueId(pub usize);
#[derive(Debug,Clone,Copy,PartialEq,Eq,Hash,PartialOrd,Ord)]
pub struct BlockId(pub usize);
#[derive(Debug,Clone,Copy,PartialEq,Eq,Hash,PartialOrd,Ord)]
pub struct LocalId(pub usize);

#[derive(Debug,Clone,PartialEq,Eq)]
pub struct IrModule{
    pub options:SemanticOptions,
    pub nominals:Vec<Nominal>,
    pub globals:Vec<Global>,
    pub functions:Vec<Function>,
}
impl IrModule{
    pub fn function(&self,id:SymbolId)->Option<&Function>{self.functions.iter().find(|f|f.symbol==id)}
    pub fn global(&self,id:SymbolId)->Option<&Global>{self.globals.iter().find(|g|g.symbol==id)}
    pub fn nominal(&self,id:SymbolId)->Option<&Nominal>{self.nominals.iter().find(|n|n.symbol==id)}
    pub fn variant(&self,id:SymbolId)->Option<(&Nominal,&Variant)>{
        self.nominals.iter().find_map(|n|match &n.kind{NominalKind::Enum(vs)=>vs.iter().find(|v|v.symbol==id).map(|v|(n,v)),_=>None})
    }
}
#[derive(Debug,Clone,PartialEq,Eq)]
pub struct Nominal{
    pub symbol:SymbolId,pub name:String,pub visibility:Visibility,pub kind:NominalKind,
}
#[derive(Debug,Clone,PartialEq,Eq)]
pub enum NominalKind{Struct(Vec<Field>),Union(Vec<Field>),Enum(Vec<Variant>)}
#[derive(Debug,Clone,PartialEq,Eq)]
pub struct Field{pub symbol:SymbolId,pub name:String,pub ty:SemanticType,pub visibility:Visibility}
#[derive(Debug,Clone,PartialEq,Eq)]
pub struct Variant{pub symbol:SymbolId,pub name:String,pub discriminant:i128,pub payload:Payload}
#[derive(Debug,Clone,PartialEq,Eq)]
pub enum Payload{Unit,Tuple(Vec<SemanticType>),Record(Vec<Field>)}
#[derive(Debug,Clone,PartialEq,Eq)]
pub struct Global{
    pub symbol:SymbolId,pub name:String,pub ty:SemanticType,pub mutable:bool,pub visibility:Visibility,
    pub storage:Storage,pub initializer:ConstExpr,pub span:Span,
}

#[derive(Debug,Clone,PartialEq,Eq)]
pub struct ConstExpr{pub ty:SemanticType,pub kind:ConstKind}
#[derive(Debug,Clone,PartialEq,Eq)]
pub enum ConstKind{
    Literal(Constant), Global(SymbolId), Function(SymbolId),
    EnumUnit(SymbolId), EnumConstructor(SymbolId),
    Aggregate(Vec<ConstExpr>), Unary{op:UnaryOp,value:Box<ConstExpr>},
    Binary{op:BinaryOp,left:Box<ConstExpr>,right:Box<ConstExpr>},
    Cast{kind:CastKind,value:Box<ConstExpr>}, SizeOf(SemanticType),AlignOf(SemanticType),
}
/// Integer bits are width-normalized two's complement; floats store IEEE bits.
/// Strings/chars retain decoded Unicode content (physical representation deferred).
#[derive(Debug,Clone,PartialEq,Eq,Hash)]
pub enum Constant{Integer(u128),Float32(u32),Float64(u64),Bool(bool),Char(char),String(String),Null}

#[derive(Debug,Clone,PartialEq,Eq)]
pub struct Function{
    pub symbol:SymbolId,pub name:String,pub signature:FunctionType,pub visibility:Visibility,
    pub foreign_abi:Option<Option<String>>, // Some(None) = extern with default ABI
    pub span:Span,pub body:Option<Body>,
}
#[derive(Debug,Clone,PartialEq,Eq)]
pub struct Body{
    pub entry:BlockId,
    pub params:Vec<ValueId>,
    pub locals:Vec<Local>,
    pub values:Vec<SemanticType>,
    pub blocks:Vec<BasicBlock>,
}
impl Body{
    pub fn value_type(&self,id:ValueId)->Option<&SemanticType>{self.values.get(id.0)}
}
#[derive(Debug,Clone,PartialEq,Eq)]
pub struct Local{
    pub id:LocalId,pub symbol:Option<SymbolId>,pub name:String,pub ty:SemanticType,pub mutable:bool,
}
#[derive(Debug,Clone,PartialEq,Eq)]
pub struct BasicBlock{
    pub id:BlockId,pub label:String,pub params:Vec<ValueId>,
    pub instructions:Vec<Instruction>,pub terminator:Option<Terminator>,
}
#[derive(Debug,Clone,PartialEq,Eq)]
pub struct Instruction{pub result:Option<ValueId>,pub kind:Inst,pub span:Span}
#[derive(Debug,Clone,PartialEq,Eq,Hash)]
pub enum Inst{
    Const(Constant),FunctionRef(SymbolId),EnumConstructorRef(SymbolId),
    Load{place:Place,volatile:bool}, Store{place:Place,value:ValueId,volatile:bool},
    AddressOf{place:Place,mutable:bool},
    Unary{op:UnaryOp,value:ValueId},
    Binary{op:BinaryOp,left:ValueId,right:ValueId},
    Cast{kind:CastKind,value:ValueId},
    Aggregate{values:Vec<ValueId>},
    TupleGet{value:ValueId,index:usize},
    EnumConstruct{variant:SymbolId,args:Vec<ValueId>},
    IsVariant{value:ValueId,variant:SymbolId},
    EnumPayload{value:ValueId,variant:SymbolId,index:usize},
    Call{callee:Callee,args:Vec<ValueId>},
    SizeOf(SemanticType),AlignOf(SemanticType),
    Length{value:ValueId},Element{value:ValueId,index:ValueId},
    RangeStart{value:ValueId},RangeEnd{value:ValueId},RangeInclusive{value:ValueId},
    /// Opaque, effectful instruction. Treat as a full optimization barrier.
    InlineAsm{body:String},
}
#[derive(Debug,Clone,Copy,PartialEq,Eq,Hash)]
pub enum CastKind{Explicit,Coerce,AssumeNonNull}
#[derive(Debug,Clone,Copy,PartialEq,Eq,Hash)]
pub enum Callee{Direct(SymbolId),Indirect(ValueId)}
#[derive(Debug,Clone,PartialEq,Eq,Hash)]
pub struct Place{pub base:PlaceBase,pub projections:Vec<Projection>}
impl Place{
    pub fn local(id:LocalId)->Self{Self{base:PlaceBase::Local(id),projections:Vec::new()}}
    pub fn global(id:SymbolId)->Self{Self{base:PlaceBase::Global(id),projections:Vec::new()}}
    pub fn deref(value:ValueId)->Self{Self{base:PlaceBase::Deref(value),projections:Vec::new()}}
    pub fn pointer_index(value:ValueId,index:ValueId)->Self{Self{base:PlaceBase::PointerIndex{value,index},projections:Vec::new()}}
    pub fn projected(mut self,projection:Projection)->Self{self.projections.push(projection);self}
}
#[derive(Debug,Clone,PartialEq,Eq,Hash)]
pub enum PlaceBase{Local(LocalId),Global(SymbolId),Deref(ValueId),PointerIndex{value:ValueId,index:ValueId}}
#[derive(Debug,Clone,PartialEq,Eq,Hash)]
pub enum Projection{Field(SymbolId),Index(ValueId)}
#[derive(Debug,Clone,PartialEq,Eq)]
pub enum Terminator{
    Jump{target:BlockId,args:Vec<ValueId>},
    Branch{condition:ValueId,then_block:BlockId,else_block:BlockId},
    Return(Option<ValueId>),
    Unreachable,
}
impl Terminator{
    pub fn successors(&self)->Vec<BlockId>{match self{Self::Jump{target,..}=>vec![*target],Self::Branch{then_block,else_block,..}=>vec![*then_block,*else_block],_=>Vec::new()}}
}
