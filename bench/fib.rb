# The cost of a call: almost all the time goes to the calls themselves.
def fib(n)
  return n if n < 2
  fib(n - 1) + fib(n - 2)
end

puts fib(38)
