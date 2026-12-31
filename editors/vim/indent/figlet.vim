if exists('b:did_indent')
  finish
endif
let b:did_indent = 1

setlocal indentexpr=FigletIndent()
setlocal indentkeys=o,O,0},0],0),0=else
setlocal nosmartindent nocindent
let b:undo_indent = 'setlocal indentexpr< indentkeys< smartindent< cindent<'

if exists('*FigletIndent')
  finish
endif

" One level deeper after a line that needs a block, the same as the previous line otherwise
function FigletIndent() abort
  let previous = prevnonblank(v:lnum - 1)
  if previous == 0
    return 0
  endif
  let line = substitute(getline(previous), '\s*\(^\|\s\)//.*$', '', '')
  let indent = indent(previous)
  let opens = line =~# '[{[(]$'
        \ || line =~# '^\s*=\s*\(each\|parallel\)\>'
        \ || line =~# '^\s*\(if\|else\|match\|each\)\>[^"]*$'
        \ || line =~# '^\s*=\s*return\s\+@ui$'
        \ || line =~# '^\s*[A-Za-z_"][^{[(]*:$'
  if getline(v:lnum) =~# '^\s*[}\])]'
    return opens ? indent : indent - shiftwidth()
  endif
  return opens ? indent + shiftwidth() : indent
endfunction
