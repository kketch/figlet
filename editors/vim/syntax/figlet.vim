if exists('b:current_syntax')
  finish
endif

syntax case match
" The mode of a line depends on a header that can be far above it
syntax sync fromstart
syntax iskeyword @,48-57,_

" A comment starts a line or follows a space, so that URLs in text are not comments
syntax match figletComment "\(^\|\s\)\zs//.*$" contains=@Spell

" Modes, each one goes up to the next
syntax region figletData matchgroup=figletDirective start="^@mode\ze\s\+data\>" end="^\ze@mode\>" contains=figletMode,figletComment,@figletValue
syntax region figletSchema matchgroup=figletDirective start="^@mode\ze\s\+schema\>" end="^\ze@mode\>" contains=figletMode,figletComment,figletTypeDecl,@figletType
syntax region figletPlan matchgroup=figletDirective start="^@mode\ze\s\+plan\>" end="^\ze@mode\>" contains=figletMode,figletComment,figletTypeHeader,figletEmbeddedUi,figletEffect,figletStatement,figletPattern,@figletExpr
syntax region figletUi matchgroup=figletDirective start="^@mode\ze\s\+ui\>" end="^\ze@mode\>" contains=figletMode,figletComment,figletTypeHeader,figletSignal,@figletNode

" Values. When two of these match at the same place, Vim takes the one that is defined last.
syntax match figletVariable "\<\h\w*\(\.\h\w*\)*" contained
syntax match figletPrim "\<\(str\|int\|num\|bool\|any\|null\)\>" contained
syntax cluster figletValue contains=figletKey,figletPlainString,figletConstant,figletNumber
syntax match figletConstant "\<\(true\|false\|null\)\>" contained
syntax match figletNumber "\(\w\|\.\)\@<!-\?\(0\|[1-9]\d*\)\(\.\d\+\)\?\([eE][+-]\?\d\+\)\?\>" contained
syntax match figletKey "\<\h[A-Za-z0-9_-]*\ze?\?\s*:" contained
syntax match figletKey +"\([^"\\]\|\\.\)*"\ze?\?\s*:+ contained
syntax match figletEscape +\\\(["\\/{}bfnrt]\|u\x\{4}\)+ contained
syntax region figletPlainString start=+"+ skip=+\\.+ end=+"+ extend contained contains=figletEscape,@Spell
syntax region figletString start=+"+ skip=+\\.+ end=+"+ extend contained contains=figletEscape,figletInterpolation,@Spell
syntax region figletInterpolation matchgroup=figletDelimiter start="{" end="}" extend contained contains=@figletExpr

syntax match figletMode "\(^@mode\s\+\)\@<=\(data\|schema\|ui\)\>" contained
syntax match figletMode "\(^@mode\s\+\)\@<=plan\>" contained nextgroup=figletFunction skipwhite

" Types
syntax cluster figletType contains=figletTypeName,figletPrim,figletConstraints,figletKey,figletPlainString,figletLiteralType,figletNumber,figletUnion
syntax match figletTypeName "\<\u\w*\>" contained
syntax match figletLiteralType "\<\(true\|false\)\>" contained
syntax match figletUnion "|" contained
syntax region figletConstraints matchgroup=figletBracket start="\(\<\(str\|int\|num\)\)\@<=(" end=")" contained contains=figletConstraint,figletPlainString,figletNumber
syntax match figletConstraint "\<\h\w*\ze\s*=" contained
syntax match figletTypeDecl "^\s*type\>" contained nextgroup=figletTypeName skipwhite
syntax region figletTypeHeader matchgroup=figletDirective start="^@\(input\|output\|props\)\>" end="$" keepend contained contains=figletComment,figletBraces,@figletType
syntax region figletBraces matchgroup=figletBracket start="{" end="}" extend contained contains=figletComment,figletBraces,@figletType

" Expressions
syntax cluster figletExpr contains=figletComment,figletVariable,figletKey,figletString,figletConstant,figletNumber,figletCall,figletMap,figletBinding,figletUnion,figletDataLiteral
syntax region figletMap matchgroup=figletBracket start="{" end="}" extend contained contains=@figletExpr
syntax region figletCall matchgroup=figletBracket start="(" end=")" extend contained contains=figletOperator,@figletExpr
syntax match figletOperator "\((\s*\)\@<=\(\h\w*\|[-=!<>+*/]\+\(\s\|$\)\@=\)" contained
syntax match figletBinding "\<as\>\ze\s\+|" contained
syntax region figletDataLiteral matchgroup=figletDirective start="@data\>" end="[]}]\@<=" contained contains=figletDataGroup
syntax region figletDataGroup matchgroup=figletBracket start="[[{]" end="[]}]" extend contained contains=figletComment,figletDataGroup,@figletValue

" Plans
syntax match figletFunction "\<\h\w*\>" contained
syntax match figletEffect "^\s*=" contained nextgroup=figletStep,figletTool skipwhite
syntax match figletTool "\<\h\w*\(\.\h\w*\)*" contained
syntax match figletStep "\<\(each\|parallel\|await_approval\|return\)\>" contained
syntax match figletStep "\<let\>" contained nextgroup=figletToolCall skipwhite
syntax region figletToolCall matchgroup=figletBracket start="(" end=")" contained contains=figletFirstTool,@figletExpr
syntax match figletFirstTool "\((\s*\)\@<=\h\w*\(\.\h\w*\)*" contained
syntax match figletStatement "^\s*\(let\|if\|else\s\+if\|else\|match\)\>" contained
syntax match figletPattern "\(^\s*\||\s*\)\@<=\(str\|int\|num\|bool\|null\)\>\ze\s*\(|\|$\)" contained
syntax region figletEmbeddedUi matchgroup=figletKeyword start="^\z(\s*\)=\s*return\s\+@ui\>" end="^\ze\z1\S" end="^\ze\z1\@!\s*\S" contained contains=figletComment,@figletNode

" These regions end with their line, unless something with `extend` goes on after it.
" The first word of a line says what the rest of it is
syntax cluster figletNode contains=figletElement,figletComponent,figletControl,figletTextLine
syntax region figletElement matchgroup=figletTag start="\(^\s*\|@ui\s\+\)\@<=\l[A-Za-z0-9_-]*" end="$" keepend contained contains=figletClass,@figletContent
syntax region figletComponent matchgroup=figletTypeName start="\(^\s*\|@ui\s\+\)\@<=\u\w*" end="$" keepend contained contains=@figletContent
syntax region figletControl matchgroup=figletKeyword start="^\s*\(if\|else\s\+if\|else\|each\)\>" end="$" keepend contained contains=figletElse,@figletExpr
syntax region figletSignal matchgroup=figletKeyword start="^signal\>" end="$" keepend contained contains=@figletExpr
syntax region figletTextLine start=+^\s*\ze"+ end="$" keepend contained contains=figletString,figletComment
syntax match figletElse "\<else\>" contained
syntax match figletClass "\(^\s*[A-Za-z0-9_.-]*\|@ui\s\+[A-Za-z0-9_.-]*\)\@<=\.[A-Za-z0-9_-]\+" contained
syntax cluster figletContent contains=figletComment,figletAttribute,figletEvent,figletInterpolation,figletEscape,figletQuotedText
syntax match figletAttribute "\s\@<=\h[A-Za-z0-9_-]*\ze=["{]" contained nextgroup=figletAttributeValue
syntax match figletAttributeValue "=" contained nextgroup=figletString,figletInterpolation
syntax match figletEvent "\s\@<=@\l\+\ze=(" contained nextgroup=figletEventValue
syntax match figletEventValue "=" contained nextgroup=figletActionCall
syntax region figletActionCall matchgroup=figletBracket start="(" end=")" extend contained contains=figletAction,@figletExpr
syntax match figletAction "\((\s*\)\@<=\h\w*" contained
" Text in quotes, as long as they are around all of it
syntax match figletQuotedText +\s\@<="\([^"\\]\|\\.\)*"\ze\s*\(//.*\)\?$+ contained contains=figletEscape,figletInterpolation

highlight default link figletComment Comment
highlight default link figletDirective PreProc
highlight default link figletMode Type
highlight default link figletConstant Boolean
highlight default link figletLiteralType Boolean
highlight default link figletNumber Number
highlight default link figletKey Identifier
highlight default link figletEscape SpecialChar
highlight default link figletPlainString String
highlight default link figletString String
highlight default link figletQuotedText String
highlight default link figletDelimiter Delimiter
highlight default link figletTypeName Type
highlight default link figletPrim Type
highlight default link figletPattern Type
highlight default link figletConstraint Identifier
highlight default link figletTypeDecl Keyword
highlight default link figletUnion Operator
highlight default link figletOperator Operator
highlight default link figletKeyword Keyword
highlight default link figletBinding Keyword
highlight default link figletEffect Keyword
highlight default link figletStep Keyword
highlight default link figletStatement Keyword
highlight default link figletElse Keyword
highlight default link figletAction Keyword
highlight default link figletFunction Function
highlight default link figletTool Function
highlight default link figletFirstTool Function
highlight default link figletTag Tag
highlight default link figletClass Special
highlight default link figletAttribute Identifier
highlight default link figletEvent Identifier

let b:current_syntax = 'figlet'
