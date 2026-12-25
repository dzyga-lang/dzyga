# Multiplies square matrices. A matrix is one array, row after row.

SIZE = 300
TIMES = 8

def multiply(a, b, to, size)
  for row in 0...size
    for column in 0...size
      sum = 0.0
      for k in 0...size
        sum += a[row * size + k] * b[k * size + column]
      end
      to << sum
    end
  end
end

a = []
b = []
for n in 0...SIZE * SIZE
  a << (n % 7).to_f + 0.5
  b << (n % 5).to_f - 1.5
end

total = 0.0
for n in 0...TIMES
  product = []
  multiply(a, b, product, SIZE)
  total += product[n * SIZE + 3]
end
puts total
